use std::collections::{BTreeMap, HashMap};
use std::io::Write;

use super::compiled_cache::{CompiledPrograms, JitCompiledCacheStats};
use crate::{
    JitOp,
    JitProgram,
    Program,
    Result,
    TynraMemory,
    TynraRunReport,
    VerifiedProgram,
    compile_source_verified,
    content_digest,
};

pub const DEFAULT_HOT_BACK_EDGE_THRESHOLD: u16 = 8;
pub const DEFAULT_SOURCE_CACHE_MAX_ENTRIES: usize = 128;
pub const DEFAULT_SOURCE_CACHE_MAX_BYTES: usize = 8 * 1024 * 1024;

/// Controls adaptive JIT behavior. A threshold of zero disables quickening,
/// which is useful for deterministic cold-tier profiling and diagnostics.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JitOptions {
    hot_back_edge_threshold: u16,
    execution_profile:       bool,
    call_feedback:           bool,
}

impl JitOptions {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            hot_back_edge_threshold: DEFAULT_HOT_BACK_EDGE_THRESHOLD,
            execution_profile:       false,
            call_feedback:           false,
        }
    }

    #[must_use]
    pub const fn with_hot_back_edge_threshold(mut self, threshold: u16) -> Self {
        self.hot_back_edge_threshold = threshold;
        self
    }

    #[must_use]
    pub const fn hot_back_edge_threshold(self) -> u16 {
        self.hot_back_edge_threshold
    }

    /// Enables per-opcode dispatch and operand-stack accounting. This is
    /// deliberately opt-in because updating the profile is not part of the
    /// normal execution fast path.
    #[must_use]
    pub const fn with_execution_profile(mut self, enabled: bool) -> Self {
        self.execution_profile = enabled;
        self
    }

    #[must_use]
    pub const fn execution_profile_enabled(self) -> bool {
        self.execution_profile
    }

    /// Opts into experimental dynamic-callee feedback independently of scalar
    /// quickening. Disabled by default: general latency acceptance is pending.
    /// A zero hot-back-edge threshold still disables all adaptive behavior.
    #[must_use]
    pub const fn with_call_feedback(mut self, enabled: bool) -> Self {
        self.call_feedback = enabled;
        self
    }

    #[must_use]
    pub const fn call_feedback_enabled(self) -> bool {
        self.call_feedback && self.quickening_enabled()
    }

    #[must_use]
    pub const fn quickening_enabled(self) -> bool {
        self.hot_back_edge_threshold != 0
    }
}

impl Default for JitOptions {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct JitStats {
    pub compiled_chunks:               usize,
    pub compiled_ops:                  usize,
    pub hot_back_edges:                u64,
    pub hot_ranges:                    usize,
    pub quickened_ops:                 usize,
    /// Number of transient operand stacks allocated because no reusable
    /// stack had enough capacity.
    pub operand_stack_allocations:     u64,
    /// Number of runs that borrowed a previously allocated operand stack.
    pub operand_stack_reuses:          u64,
    /// Stacks currently retained for future non-reentrant executions.
    pub cached_operand_stacks:         usize,
    /// Total capacity of the retained operand stacks.
    pub cached_operand_stack_capacity: usize,
    /// Nonempty function-frame allocations during executions (main excluded).
    pub frame_memory_allocations:      u64,
    /// Reuses of completely cleared function memory within one execution.
    pub frame_memory_reuses:           u64,
    /// Maximum simultaneously active Tynra calls, excluding main.
    pub peak_call_depth:               usize,
    /// Peak idle frame memory within any run; no frames survive a run.
    pub peak_idle_frame_bytes:         usize,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct JitCacheStats {
    pub programs:                      usize,
    pub source_programs:               usize,
    pub source_bytes:                  usize,
    pub source_hits:                   u64,
    pub source_misses:                 u64,
    pub source_compilations:           u64,
    pub source_evictions:              u64,
    pub source_bypasses:               u64,
    pub compiled_chunks:               usize,
    pub compiled_ops:                  usize,
    pub hot_back_edges:                u64,
    pub hot_ranges:                    usize,
    pub quickened_ops:                 usize,
    pub operand_stack_allocations:     u64,
    pub operand_stack_reuses:          u64,
    pub cached_operand_stacks:         usize,
    pub cached_operand_stack_capacity: usize,
    pub frame_memory_allocations:      u64,
    pub frame_memory_reuses:           u64,
    pub peak_call_depth:               usize,
    pub peak_idle_frame_bytes:         usize,
}

/// Operand-stack traffic attributed to one lowered JIT opcode.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct JitOpcodeProfile {
    pub dispatches:           u64,
    pub operand_stack_pushes: u64,
    pub operand_stack_pops:   u64,
}

/// Optional execution attribution for a compiled JIT program.
///
/// The profile counts the actual lowered opcodes dispatched during successful
/// or failing runs. Stack traffic is the opcode's verified stack effect, so it
/// includes stack work that a fused operation intentionally eliminates.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct JitExecutionProfile {
    pub dispatches:                u64,
    pub operand_stack_pushes:      u64,
    pub operand_stack_pops:        u64,
    pub max_operand_stack_depth:   usize,
    /// Attempts observed while a site is sampling, including failing ones.
    pub feedback_samples:          u64,
    pub specialization_hits:       u64,
    pub specialization_misses:     u64,
    pub specialization_promotions: u64,
    pub specialization_demotions:  u64,
    /// Successful dynamic entries observed by the bounded call-site sampler.
    pub call_feedback_samples:     u64,
    pub call_guard_hits:           u64,
    pub call_guard_misses:         u64,
    pub call_specializations:      u64,
    pub call_deoptimizations:      u64,
    pub opcodes:                   BTreeMap<String, JitOpcodeProfile>,
}

impl JitExecutionProfile {
    pub(super) fn allocation_bytes(&self) -> usize {
        self.opcodes.keys().fold(
            self.opcodes
                .len()
                .saturating_mul(size_of::<(String, JitOpcodeProfile)>()),
            |bytes, name| bytes.saturating_add(name.capacity()),
        )
    }

    pub(crate) fn record(&mut self, op: JitOp, stack_depth: usize) {
        let (pushes, pops) = op.operand_stack_traffic();
        self.dispatches = self.dispatches.saturating_add(1);
        self.operand_stack_pushes = self.operand_stack_pushes.saturating_add(pushes as u64);
        self.operand_stack_pops = self.operand_stack_pops.saturating_add(pops as u64);
        self.max_operand_stack_depth = self
            .max_operand_stack_depth
            .max(stack_depth.saturating_sub(pops).saturating_add(pushes));
        let entry = self.opcodes.entry(op.profile_name().to_owned()).or_default();
        entry.dispatches = entry.dispatches.saturating_add(1);
        entry.operand_stack_pushes = entry.operand_stack_pushes.saturating_add(pushes as u64);
        entry.operand_stack_pops = entry.operand_stack_pops.saturating_add(pops as u64);
    }
}

#[derive(Debug, Clone)]
struct SourceCacheEntry {
    source:    String,
    program:   VerifiedProgram,
    last_used: u64,
}

#[derive(Debug, Clone)]
pub struct JitCache {
    cache:                    CompiledPrograms,
    source_cache:             HashMap<[u8; 16], Vec<SourceCacheEntry>>,
    source_cache_bytes:       usize,
    source_access_clock:      u64,
    source_hits:              u64,
    source_misses:            u64,
    source_compilations:      u64,
    source_evictions:         u64,
    source_bypasses:          u64,
    source_cache_max_entries: usize,
    source_cache_max_bytes:   usize,
    options:                  JitOptions,
}

impl Default for JitCache {
    fn default() -> Self {
        Self {
            cache:                    CompiledPrograms::default(),
            source_cache:             HashMap::new(),
            source_cache_bytes:       0,
            source_access_clock:      0,
            source_hits:              0,
            source_misses:            0,
            source_compilations:      0,
            source_evictions:         0,
            source_bypasses:          0,
            source_cache_max_entries: DEFAULT_SOURCE_CACHE_MAX_ENTRIES,
            source_cache_max_bytes:   DEFAULT_SOURCE_CACHE_MAX_BYTES,
            options:                  JitOptions::default(),
        }
    }
}

impl JitCache {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn with_options(options: JitOptions) -> Self {
        Self {
            options,
            ..Self::default()
        }
    }

    #[must_use]
    pub fn options(&self) -> JitOptions {
        self.options
    }

    /// Bound the exact-source verified-program cache. Either limit may be
    /// zero to disable source caching while retaining the compiled JIT cache.
    #[must_use]
    pub fn with_source_cache_limits(mut self, max_entries: usize, max_source_bytes: usize) -> Self {
        self.cache.clear_transient();
        self.source_cache_max_entries = max_entries;
        self.source_cache_max_bytes = max_source_bytes;
        while self.source_cache_len() > max_entries || self.source_cache_bytes > max_source_bytes {
            if !self.evict_lru_source() {
                break;
            }
        }
        self
    }

    /// Bound reusable compiled entries independently of source caching. Either
    /// zero disables retention and makes both effective limits zero. Limits
    /// apply after every compile/run, including failing runs and lazy growth.
    /// See [`JitCompiledCacheStats`] for the precise byte-accounting boundary.
    #[must_use]
    pub fn with_compiled_cache_limits(mut self, max_entries: usize, max_retained_bytes: usize) -> Self {
        self.cache.set_limits(max_entries, max_retained_bytes);
        self
    }

    #[must_use]
    pub fn compiled_cache_max_entries(&self) -> usize {
        self.cache.max_entries()
    }

    #[must_use]
    pub fn compiled_cache_byte_limit(&self) -> usize {
        self.cache.byte_limit()
    }

    #[must_use]
    pub fn compiled_cache_stats(&self) -> JitCompiledCacheStats {
        self.cache.stats()
    }

    /// Release compiled entries, table capacity and any compile-only result.
    /// Source entries and lifetime activity counters are preserved.
    pub fn clear_compiled_cache(&mut self) {
        self.cache.clear();
    }

    #[must_use]
    pub fn source_cache_max_entries(&self) -> usize {
        self.source_cache_max_entries
    }

    #[must_use]
    pub fn source_cache_byte_limit(&self) -> usize {
        self.source_cache_max_bytes
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.cache.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.cache.is_empty()
    }

    /// Number of exact source strings with a cached verified compilation.
    pub fn source_cache_len(&self) -> usize {
        self.source_cache.values().map(Vec::len).sum()
    }

    /// Exact source text bytes retained by the verified-program cache.
    #[must_use]
    pub fn source_cache_bytes(&self) -> usize {
        self.source_cache_bytes
    }

    /// Lower `program` into a cached JIT-compiled form.
    ///
    /// # Errors
    ///
    /// Returns [`Err`] if bytecode verification of `program` fails.
    pub fn compile(&mut self, program: &Program) -> crate::Result<&JitProgram> {
        self.cache.clear_transient();
        let verified = VerifiedProgram::verify(program.clone())?;
        self.compile_verified(&verified)
    }

    /// Lower an already-verified program into a cached JIT-compiled form.
    /// Oversized/disabled-cache results use one non-reusable temporary slot,
    /// outside the entry budget, cleared by the next mutable cache operation.
    ///
    /// # Errors
    ///
    /// Returns [`Err`] if JIT lowering of `verified` fails.
    pub fn compile_verified(&mut self, verified: &VerifiedProgram) -> Result<&JitProgram> {
        self.cache.compile(verified, self.options)
    }

    #[must_use]
    pub fn stats(&self) -> JitCacheStats {
        let mut stats = self
            .cache
            .values()
            .fold(JitCacheStats::default(), |mut stats, program| {
                let program_stats = program.stats();
                stats.programs += 1;
                stats.compiled_chunks += program_stats.compiled_chunks;
                stats.compiled_ops += program_stats.compiled_ops;
                stats.hot_back_edges += program_stats.hot_back_edges;
                stats.hot_ranges += program_stats.hot_ranges;
                stats.quickened_ops += program_stats.quickened_ops;
                stats.operand_stack_allocations += program_stats.operand_stack_allocations;
                stats.operand_stack_reuses += program_stats.operand_stack_reuses;
                stats.cached_operand_stacks += program_stats.cached_operand_stacks;
                stats.cached_operand_stack_capacity += program_stats.cached_operand_stack_capacity;
                stats.frame_memory_allocations += program_stats.frame_memory_allocations;
                stats.frame_memory_reuses += program_stats.frame_memory_reuses;
                stats.peak_call_depth = stats.peak_call_depth.max(program_stats.peak_call_depth);
                stats.peak_idle_frame_bytes = stats.peak_idle_frame_bytes.max(program_stats.peak_idle_frame_bytes);
                stats
            });
        stats.source_programs = self.source_cache_len();
        stats.source_bytes = self.source_cache_bytes;
        stats.source_hits = self.source_hits;
        stats.source_misses = self.source_misses;
        stats.source_compilations = self.source_compilations;
        stats.source_evictions = self.source_evictions;
        stats.source_bypasses = self.source_bypasses;
        stats
    }

    /// Verify `program` and run it through the JIT, writing program output to `stdout`.
    ///
    /// # Errors
    ///
    /// Returns [`Err`] if verification, JIT lowering, or program execution fails.
    pub fn run_program(
        &mut self,
        program: &Program,
        stdout: &mut dyn Write,
        inputs: Vec<String>,
    ) -> Result<TynraMemory> {
        self.cache.clear_transient();
        let verified = VerifiedProgram::verify(program.clone())?;
        self.run_program_unchecked(&verified, stdout, inputs)
    }

    /// Run an already-verified `program` through the JIT.
    ///
    /// # Errors
    ///
    /// Returns [`Err`] if JIT lowering or program execution fails.
    pub fn run_verified_program(
        &mut self,
        verified: &VerifiedProgram,
        stdout: &mut dyn Write,
        inputs: Vec<String>,
    ) -> Result<TynraMemory> {
        self.run_program_unchecked(verified, stdout, inputs)
    }

    /// Verify `program` and run it with the given system args/env.
    ///
    /// # Errors
    ///
    /// Returns [`Err`] if verification, JIT lowering, or program execution fails.
    pub fn run_program_with_env(
        &mut self,
        program: &Program,
        stdout: &mut dyn Write,
        inputs: Vec<String>,
        sys_args: Vec<String>,
        sys_env: HashMap<String, String>,
    ) -> Result<TynraMemory> {
        self.cache.clear_transient();
        let verified = VerifiedProgram::verify(program.clone())?;
        self.run_program_with_env_unchecked(&verified, stdout, inputs, sys_args, sys_env)
    }

    /// Run an already-verified `program` with the given system args/env.
    ///
    /// # Errors
    ///
    /// Returns [`Err`] if JIT lowering or program execution fails.
    pub fn run_verified_program_with_env(
        &mut self,
        verified: &VerifiedProgram,
        stdout: &mut dyn Write,
        inputs: Vec<String>,
        sys_args: Vec<String>,
        sys_env: HashMap<String, String>,
    ) -> Result<TynraMemory> {
        self.run_program_with_env_unchecked(verified, stdout, inputs, sys_args, sys_env)
    }

    /// Verify `program` and run it, collecting a [`TynraRunReport`].
    ///
    /// # Errors
    ///
    /// Returns [`Err`] if verification, JIT lowering, or program execution fails.
    pub fn run_program_report(
        &mut self,
        program: &Program,
        stdout: &mut dyn Write,
        inputs: Vec<String>,
    ) -> Result<TynraRunReport> {
        self.cache.clear_transient();
        let verified = VerifiedProgram::verify(program.clone())?;
        self.run_program_report_unchecked(&verified, stdout, inputs)
    }

    /// Run an already-verified `program`, collecting a [`TynraRunReport`].
    ///
    /// # Errors
    ///
    /// Returns [`Err`] if JIT lowering or program execution fails.
    pub fn run_verified_program_report(
        &mut self,
        verified: &VerifiedProgram,
        stdout: &mut dyn Write,
        inputs: Vec<String>,
    ) -> Result<TynraRunReport> {
        self.run_program_report_unchecked(verified, stdout, inputs)
    }

    /// Run without re-verifying from a verification token.
    pub(crate) fn run_program_unchecked(
        &mut self,
        verified: &VerifiedProgram,
        stdout: &mut dyn Write,
        inputs: Vec<String>,
    ) -> Result<TynraMemory> {
        self.cache
            .run(verified, self.options, |compiled| compiled.run(stdout, inputs))
    }

    pub(crate) fn run_program_with_env_unchecked(
        &mut self,
        verified: &VerifiedProgram,
        stdout: &mut dyn Write,
        inputs: Vec<String>,
        sys_args: Vec<String>,
        sys_env: HashMap<String, String>,
    ) -> Result<TynraMemory> {
        self.cache
            .run(verified, self.options, |compiled| compiled.run_with_env(stdout, inputs, sys_args, sys_env))
    }

    pub(crate) fn run_program_report_unchecked(
        &mut self,
        verified: &VerifiedProgram,
        stdout: &mut dyn Write,
        inputs: Vec<String>,
    ) -> Result<TynraRunReport> {
        self.cache
            .run(verified, self.options, |compiled| compiled.run_report(stdout, inputs))
    }

    /// Compile `source` (using the exact-source cache) and run it through the JIT.
    ///
    /// # Errors
    ///
    /// Returns [`Err`] if source compilation/verification or program execution fails.
    pub fn run_source(&mut self, source: &str, stdout: &mut dyn Write, inputs: Vec<String>) -> Result<TynraMemory> {
        let program = self.compile_source_cached(source)?;
        self.run_verified_program(&program, stdout, inputs)
    }

    /// Compile `source` (using the exact-source cache) and run it, collecting a report.
    ///
    /// # Errors
    ///
    /// Returns [`Err`] if source compilation/verification or program execution fails.
    pub fn run_source_report(
        &mut self,
        source: &str,
        stdout: &mut dyn Write,
        inputs: Vec<String>,
    ) -> Result<TynraRunReport> {
        let program = self.compile_source_cached(source)?;
        self.run_verified_program_report(&program, stdout, inputs)
    }

    fn compile_source_cached(&mut self, source: &str) -> Result<VerifiedProgram> {
        let digest = content_digest(source.as_bytes());
        self.compile_source_cached_with_digest(source, digest)
    }

    fn compile_source_cached_with_digest(&mut self, source: &str, digest: [u8; 16]) -> Result<VerifiedProgram> {
        self.cache.clear_transient();
        let access = self.next_source_access();
        let cached = self.source_cache.get_mut(&digest).and_then(|entries| {
            entries.iter_mut().find(|entry| entry.source == source).map(|entry| {
                entry.last_used = access;
                entry.program.clone()
            })
        });
        if let Some(program) = cached {
            self.source_hits = self.source_hits.saturating_add(1);
            return Ok(program);
        }

        self.source_misses = self.source_misses.saturating_add(1);
        let program = compile_source_verified(source)?;
        self.source_compilations = self.source_compilations.saturating_add(1);
        self.insert_source_cache(digest, source, &program, access);
        Ok(program)
    }

    fn next_source_access(&mut self) -> u64 {
        if self.source_access_clock == u64::MAX {
            // Renumber unique ages across every collision bucket before they can tie.
            // Only references move; source/program owners and bucket order stay intact.
            let mut ordered: Vec<_> = self
                .source_cache
                .values_mut()
                .flat_map(|entries| entries.iter_mut())
                .collect();
            ordered.sort_unstable_by_key(|entry| entry.last_used);
            self.source_access_clock = 0;
            for entry in ordered {
                self.source_access_clock += 1;
                entry.last_used = self.source_access_clock;
            }
        }
        self.source_access_clock += 1;
        self.source_access_clock
    }

    fn insert_source_cache(&mut self, digest: [u8; 16], source: &str, program: &VerifiedProgram, last_used: u64) {
        let source_bytes = source.len();
        let max_entries = self.source_cache_max_entries;
        let max_bytes = self.source_cache_max_bytes;
        if max_entries == 0 || max_bytes == 0 || source_bytes > max_bytes {
            self.source_bypasses = self.source_bypasses.saturating_add(1);
            return;
        }

        while self.source_cache_len() >= max_entries || self.source_cache_bytes.saturating_add(source_bytes) > max_bytes
        {
            if !self.evict_lru_source() {
                self.source_bypasses = self.source_bypasses.saturating_add(1);
                return;
            }
        }

        self.source_cache.entry(digest).or_default().push(SourceCacheEntry {
            source: source.to_owned(),
            program: program.clone(),
            last_used,
        });
        self.source_cache_bytes += source_bytes;
    }

    fn evict_lru_source(&mut self) -> bool {
        let oldest = self
            .source_cache
            .iter()
            .flat_map(|(digest, entries)| {
                entries
                    .iter()
                    .enumerate()
                    .map(move |(index, entry)| (entry.last_used, *digest, index))
            })
            .min();
        let Some((_, digest, index)) = oldest else {
            return false;
        };

        let (removed_bytes, remove_bucket) = {
            let entries = self.source_cache.get_mut(&digest).expect("LRU source bucket exists");
            let entry = entries.remove(index);
            (entry.source.len(), entries.is_empty())
        };
        if remove_bucket {
            self.source_cache.remove(&digest);
        }
        self.source_cache_bytes = self.source_cache_bytes.saturating_sub(removed_bytes);
        self.source_evictions = self.source_evictions.saturating_add(1);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOOP: &str = r"
        let i = 0
        while i < 4 {
          i = i + 1
        }
        print i
    ";

    fn run_source_with_digest(cache: &mut JitCache, source: &str, digest: [u8; 16]) -> Vec<u8> {
        let program = cache
            .compile_source_cached_with_digest(source, digest)
            .expect("source compiles");
        let mut stdout = Vec::new();
        cache
            .run_verified_program(&program, &mut stdout, Vec::new())
            .expect("source runs");
        stdout
    }

    #[test]
    fn source_cache_limits_have_bounded_defaults_and_are_configurable() {
        let defaults = JitCache::new();
        assert_eq!(defaults.source_cache_max_entries(), DEFAULT_SOURCE_CACHE_MAX_ENTRIES);
        assert_eq!(defaults.source_cache_byte_limit(), DEFAULT_SOURCE_CACHE_MAX_BYTES);

        let configured = JitCache::new().with_source_cache_limits(3, 1_024);
        assert_eq!(configured.source_cache_max_entries(), 3);
        assert_eq!(configured.source_cache_byte_limit(), 1_024);
    }

    #[test]
    fn configurable_threshold_quickens_at_the_requested_back_edge() {
        let program = compile_source_verified(LOOP).unwrap();
        let mut cache = JitCache::with_options(JitOptions::new().with_hot_back_edge_threshold(1));
        let mut stdout = Vec::new();
        cache.run_verified_program(&program, &mut stdout, Vec::new()).unwrap();

        let stats = cache.stats();
        assert!(stats.hot_back_edges >= 1);
        assert!(stats.hot_ranges >= 1);
        assert!(stats.quickened_ops >= 1);
    }

    #[test]
    fn zero_threshold_keeps_the_cold_tier_stable() {
        let program = compile_source_verified(LOOP).unwrap();
        let mut cache = JitCache::with_options(JitOptions::new().with_hot_back_edge_threshold(0));
        cache
            .run_verified_program(&program, &mut Vec::new(), Vec::new())
            .unwrap();

        let stats = cache.stats();
        assert_eq!(stats.hot_back_edges, 0);
        assert_eq!(stats.hot_ranges, 0);
        assert_eq!(stats.quickened_ops, 0);
    }

    #[test]
    fn repeated_source_runs_reuse_verified_compilation() {
        let mut cache = JitCache::new();
        for _ in 0..2 {
            let mut stdout = Vec::new();
            cache
                .run_source(LOOP, &mut stdout, Vec::new())
                .expect("source should run");
            assert_eq!(stdout, b"4\n");
        }

        assert_eq!(cache.source_cache_len(), 1);
        assert_eq!(cache.source_cache_bytes(), LOOP.len());
        let stats = cache.stats();
        assert_eq!(stats.source_programs, 1);
        assert_eq!(stats.source_bytes, LOOP.len());
        assert_eq!(stats.source_hits, 1);
        assert_eq!(stats.source_misses, 1);
        assert_eq!(stats.source_compilations, 1);
        assert_eq!(stats.source_evictions, 0);
        assert_eq!(stats.source_bypasses, 0);
        assert_eq!(cache.len(), 1);
    }

    #[test]
    fn source_cache_uses_exact_source_identity() {
        let mut cache = JitCache::new();
        for (source, expected) in [("print 1", b"1\n"), ("print 2", b"2\n")] {
            let mut stdout = Vec::new();
            cache
                .run_source(source, &mut stdout, Vec::new())
                .expect("source should run");
            assert_eq!(stdout, expected);
        }

        assert_eq!(cache.source_cache_len(), 2);
        assert_eq!(cache.len(), 2);
    }

    #[test]
    fn same_digest_bucket_still_requires_exact_source_identity() {
        let mut cache = JitCache::new();
        let forced_collision = [0xA5; 16];

        assert_eq!(run_source_with_digest(&mut cache, "print 1", forced_collision), b"1\n");
        assert_eq!(run_source_with_digest(&mut cache, "print 2", forced_collision), b"2\n");
        assert_eq!(run_source_with_digest(&mut cache, "print 1", forced_collision), b"1\n");

        let stats = cache.stats();
        assert_eq!(stats.source_programs, 2);
        assert_eq!(stats.source_hits, 1);
        assert_eq!(stats.source_misses, 2);
        assert_eq!(stats.source_compilations, 2);
    }

    #[test]
    fn entry_limit_evicts_lru_source_and_recompiles_on_next_use() {
        let mut cache = JitCache::new().with_source_cache_limits(1, 1_024);

        for (source, expected) in [
            ("print 1", &b"1\n"[..]),
            ("print 2", &b"2\n"[..]),
            ("print 1", &b"1\n"[..]),
        ] {
            let mut stdout = Vec::new();
            cache.run_source(source, &mut stdout, Vec::new()).expect("source runs");
            assert_eq!(stdout, expected);
        }

        let stats = cache.stats();
        assert_eq!(stats.source_programs, 1);
        assert_eq!(stats.source_misses, 3);
        assert_eq!(stats.source_compilations, 3);
        assert_eq!(stats.source_evictions, 2);
        assert_eq!(stats.source_bypasses, 0);
        assert_eq!(cache.len(), 2, "compiled JIT programs remain reusable");
    }

    #[test]
    fn source_hits_refresh_deterministic_lru_order() {
        let mut cache = JitCache::new().with_source_cache_limits(2, 1_024);
        for source in ["print 1", "print 2", "print 1", "print 3", "print 1"] {
            cache
                .run_source(source, &mut Vec::new(), Vec::new())
                .expect("source runs");
        }
        let before_reloading_evicted = cache.stats();
        assert_eq!(before_reloading_evicted.source_hits, 2);
        assert_eq!(before_reloading_evicted.source_misses, 3);
        assert_eq!(before_reloading_evicted.source_evictions, 1);

        cache
            .run_source("print 2", &mut Vec::new(), Vec::new())
            .expect("evicted source recompiles");
        let stats = cache.stats();
        assert_eq!(stats.source_programs, 2);
        assert_eq!(stats.source_compilations, 4);
        assert_eq!(stats.source_evictions, 2);
    }

    #[test]
    fn source_clock_rollover_preserves_lru_with_colliding_digests() {
        let mut cache = JitCache::new().with_source_cache_limits(2, 1_024);
        let forced_collision = [0xA5; 16];
        cache.source_access_clock = u64::MAX - 2;

        for (source, expected) in [
            ("print 1", b"1\n"),
            ("print 2", b"2\n"),
            ("print 1", b"1\n"),
            ("print 3", b"3\n"),
            ("print 1", b"1\n"),
        ] {
            assert_eq!(run_source_with_digest(&mut cache, source, forced_collision), expected);
        }
        let before_reloading_evicted = cache.stats();
        assert_eq!(before_reloading_evicted.source_hits, 2);
        assert_eq!(before_reloading_evicted.source_misses, 3);
        assert_eq!(before_reloading_evicted.source_compilations, 3);
        assert_eq!(before_reloading_evicted.source_evictions, 1);
        assert_eq!(before_reloading_evicted.source_bytes, 2 * "print 1".len());

        assert_eq!(run_source_with_digest(&mut cache, "print 2", forced_collision), b"2\n");
        let stats = cache.stats();
        assert_eq!(stats.source_programs, 2);
        assert_eq!(stats.source_compilations, 4);
        assert_eq!(stats.source_evictions, 2);
        assert_eq!(cache.len(), 3, "source eviction preserves independent compiled entries");
    }

    #[test]
    fn source_clock_rollover_preserves_cross_bucket_byte_limit_lru() {
        let byte_limit = 3 * "print 1".len();
        let mut cache = JitCache::new().with_source_cache_limits(8, byte_limit);
        cache.source_access_clock = u64::MAX - 3;

        for (source, digest, expected) in [
            ("print 1", [0xF0; 16], b"1\n"),
            ("print 2", [0xE0; 16], b"2\n"),
            ("print 3", [0x10; 16], b"3\n"),
            ("print 4", [0x00; 16], b"4\n"),
            ("print 5", [0x20; 16], b"5\n"),
            ("print 6", [0x30; 16], b"6\n"),
            ("print 4", [0x00; 16], b"4\n"),
        ] {
            assert_eq!(run_source_with_digest(&mut cache, source, digest), expected);
        }
        let stats = cache.stats();
        assert_eq!(stats.source_hits, 1);
        assert_eq!(stats.source_misses, 6);
        assert_eq!(stats.source_compilations, 6);
        assert_eq!(stats.source_evictions, 3);
        assert_eq!(stats.source_programs, 3);
        assert_eq!(stats.source_bytes, byte_limit);
        assert_eq!(cache.source_cache.len(), 3, "eviction removes empty digest buckets");
        assert_eq!(cache.len(), 6);
    }

    #[test]
    fn source_clock_rollover_keeps_cloned_cache_recency_independent() {
        let mut cache = JitCache::new().with_source_cache_limits(2, 1_024);
        let forced_collision = [0xA5; 16];
        cache.source_access_clock = u64::MAX - 2;
        assert_eq!(run_source_with_digest(&mut cache, "print 1", forced_collision), b"1\n");
        assert_eq!(run_source_with_digest(&mut cache, "print 2", forced_collision), b"2\n");
        let mut cloned = cache.clone();

        assert_eq!(run_source_with_digest(&mut cache, "print 1", forced_collision), b"1\n");
        assert_eq!(run_source_with_digest(&mut cache, "print 3", forced_collision), b"3\n");
        assert_eq!(run_source_with_digest(&mut cache, "print 1", forced_collision), b"1\n");
        assert_eq!(cache.stats().source_hits, 2);
        assert_eq!(cloned.source_access_clock, u64::MAX);
        assert_eq!(cloned.stats().source_hits, 0);

        assert_eq!(run_source_with_digest(&mut cloned, "print 2", forced_collision), b"2\n");
        assert_eq!(run_source_with_digest(&mut cloned, "print 3", forced_collision), b"3\n");
        assert_eq!(run_source_with_digest(&mut cloned, "print 2", forced_collision), b"2\n");
        for stats in [cache.stats(), cloned.stats()] {
            assert_eq!(stats.source_hits, 2);
            assert_eq!(stats.source_misses, 3);
            assert_eq!(stats.source_compilations, 3);
            assert_eq!(stats.source_evictions, 1);
            assert_eq!(stats.source_programs, 2);
            assert_eq!(stats.source_bytes, 2 * "print 1".len());
        }
    }

    #[test]
    fn source_clock_rollover_preserves_empty_cache_error_and_bypass_accounting() {
        for (max_entries, max_bytes) in [(0, 1_024), (4, 0), (4, "print 1".len() - 1)] {
            let mut cache = JitCache::new().with_source_cache_limits(max_entries, max_bytes);
            cache.source_access_clock = u64::MAX;
            assert!(cache.compile_source_cached("print").is_err());
            for _ in 0..2 {
                assert_eq!(run_source_with_digest(&mut cache, "print 1", [0xA5; 16]), b"1\n");
            }
            let stats = cache.stats();
            assert_eq!(stats.source_programs, 0);
            assert_eq!(stats.source_bytes, 0);
            assert_eq!(stats.source_hits, 0);
            assert_eq!(stats.source_misses, 3);
            assert_eq!(stats.source_compilations, 2);
            assert_eq!(stats.source_evictions, 0);
            assert_eq!(stats.source_bypasses, 2);
            assert_eq!(cache.len(), 1, "bypassed sources still reuse the compiled cache");
        }
    }

    #[test]
    fn byte_limit_is_enforced_and_oversized_sources_are_not_retained() {
        let one_source_bytes = "print 1".len();
        let mut cache = JitCache::new().with_source_cache_limits(4, one_source_bytes);
        cache
            .run_source("print 1", &mut Vec::new(), Vec::new())
            .expect("first source runs");
        cache
            .run_source("print 2", &mut Vec::new(), Vec::new())
            .expect("second source runs");
        assert_eq!(cache.source_cache_len(), 1);
        assert_eq!(cache.source_cache_bytes(), one_source_bytes);
        assert_eq!(cache.stats().source_evictions, 1);

        let mut bypassed = JitCache::new().with_source_cache_limits(4, one_source_bytes - 1);
        for _ in 0..2 {
            bypassed
                .run_source("print 1", &mut Vec::new(), Vec::new())
                .expect("oversized source still runs");
        }
        let stats = bypassed.stats();
        assert_eq!(stats.source_programs, 0);
        assert_eq!(stats.source_bytes, 0);
        assert_eq!(stats.source_misses, 2);
        assert_eq!(stats.source_compilations, 2);
        assert_eq!(stats.source_bypasses, 2);
    }
}
