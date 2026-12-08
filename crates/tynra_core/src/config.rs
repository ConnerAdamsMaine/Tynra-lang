use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use toml::Value as TomlValue;

use crate::{ModuleCapabilities, Result, TynraError, VmSettings, content_digest};

const CONFIG_FILE: &str = "Config.toml";
const MAX_CONFIG_BYTES: usize = 1024 * 1024;

/// A module entry declared by the project configuration. `Config.toml` is
/// deliberately authoritative when it names a module; legacy `tynra.json`
/// entries remain available for projects that have not migrated yet.
#[derive(Debug, Clone)]
pub(crate) struct ConfigModule {
    pub(crate) path:         String,
    pub(crate) capabilities: ModuleCapabilities,
}

/// Policy discovered from the nearest ancestor `Config.toml`.
#[derive(Debug, Clone)]
pub(crate) struct ProjectConfig {
    project_root:               PathBuf,
    require_configured_modules: bool,
    root_capabilities:          ModuleCapabilities,
    vm_settings:                VmSettings,
    modules:                    HashMap<String, ConfigModule>,
    input:                      Option<(PathBuf, [u8; 16])>,
}

/// What root code receives when a project has no `Config.toml` at all.
///
/// The default is deny-all (owner decision 2026-11-16, SEC-03). A present
/// `Config.toml` is always authoritative for its declared grants; this policy
/// only governs the no-config case.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RootGrantFallback {
    DenyAll,
}

impl RootGrantFallback {
    pub(crate) fn capabilities(self) -> ModuleCapabilities {
        ModuleCapabilities::none()
    }
}

impl ProjectConfig {
    /// Loads the closest `Config.toml` above the entry point, matching the
    /// project-root discovery users expect from Cargo.
    ///
    /// Without a config the behavior is deny-all (owner decision 2026-11-16,
    /// SEC-03). Imports stay confined to the entry file's directory.
    pub(crate) fn load_for_entry(entry_file: &Path, fallback: RootGrantFallback) -> Result<Self> {
        let entry_parent = entry_file
            .parent()
            .ok_or_else(|| TynraError::compile("File error: module root has no parent directory"))?;
        for directory in entry_parent.ancestors() {
            let config_path = directory.join(CONFIG_FILE);
            if !config_path.is_file() {
                continue;
            }
            let root = directory
                .canonicalize()
                .map_err(|error| TynraError::compile(format!("Config.toml project root error: {error}")))?;
            let canonical_config = config_path
                .canonicalize()
                .map_err(|error| TynraError::compile(format!("Config.toml read error: {error}")))?;
            if canonical_config.parent() != Some(root.as_path()) {
                return Err(TynraError::compile("Config.toml must not be a symlink outside its project root"));
            }
            let bytes = read_limited(&canonical_config, MAX_CONFIG_BYTES, "Config.toml")?;
            let text = std::str::from_utf8(&bytes)
                .map_err(|error| TynraError::compile(format!("Config.toml must be UTF-8: {error}")))?;
            let value: TomlValue = text
                .parse()
                .map_err(|error| TynraError::compile(format!("Config.toml parse error: {error}")))?;
            return Self::parse(root, canonical_config, bytes, value);
        }

        Ok(Self {
            project_root:               entry_parent.to_path_buf(),
            require_configured_modules: false,
            root_capabilities:          fallback.capabilities(),
            vm_settings:                VmSettings::default(),
            modules:                    HashMap::new(),
            input:                      None,
        })
    }

    fn parse(project_root: PathBuf, config_path: PathBuf, bytes: Vec<u8>, value: TomlValue) -> Result<Self> {
        let root = value
            .as_table()
            .ok_or_else(|| TynraError::compile("Config.toml must contain a top-level table"))?;
        reject_unknown_fields(
            root,
            &["package", "vm", "permissions", "rules", "modules"],
            "Config.toml",
        )?;
        validate_package(root.get("package"))?;

        let rules = optional_table(root.get("rules"), "rules")?;
        if let Some(rules) = rules {
            reject_unknown_fields(rules, &["require_configured_modules"], "rules")?;
        }
        let require_configured_modules = rules
            .map(|table| optional_bool(table.get("require_configured_modules"), "rules.require_configured_modules"))
            .transpose()?
            .flatten()
            .unwrap_or(false);

        let permissions = optional_table(root.get("permissions"), "permissions")?;
        if let Some(permissions) = permissions {
            reject_unknown_fields(permissions, &["codebase"], "permissions")?;
        }
        let root_capabilities = permissions
            .and_then(|table| table.get("codebase"))
            .map(|value| parse_capability_list(value, "permissions.codebase"))
            .transpose()?
            .unwrap_or_else(ModuleCapabilities::all);

        let vm = optional_table(root.get("vm"), "vm")?;
        if let Some(vm) = vm {
            reject_unknown_fields(vm, &["max_call_depth"], "vm")?;
        }
        let vm_settings = vm
            .and_then(|table| table.get("max_call_depth"))
            .map(|value| VmSettings::with_max_call_depth(parse_usize(value, "vm.max_call_depth")?))
            .transpose()?
            .unwrap_or_default();

        let modules = parse_modules(root.get("modules"))?;

        Ok(Self {
            project_root,
            require_configured_modules,
            root_capabilities,
            vm_settings,
            modules,
            input: Some((config_path, content_digest(&bytes))),
        })
    }

    pub(crate) fn project_root(&self) -> &Path {
        &self.project_root
    }

    pub(crate) const fn require_configured_modules(&self) -> bool {
        self.require_configured_modules
    }

    pub(crate) const fn root_capabilities(&self) -> ModuleCapabilities {
        self.root_capabilities
    }

    pub(crate) const fn vm_settings(&self) -> VmSettings {
        self.vm_settings
    }

    pub(crate) fn module(&self, name: &str) -> Option<ConfigModule> {
        self.modules.get(name).cloned()
    }

    pub(crate) fn input(&self) -> Option<(PathBuf, [u8; 16])> {
        self.input.clone()
    }
}

fn validate_package(value: Option<&TomlValue>) -> Result<()> {
    let Some(package) = value else {
        return Ok(());
    };
    let package = package
        .as_table()
        .ok_or_else(|| TynraError::compile("Config.toml field \"package\" must be a table"))?;
    reject_unknown_fields(package, &["name", "version", "description", "author", "authors"], "package")?;
    for field in ["name", "version", "description", "author"] {
        let _ = optional_string(package.get(field), &format!("package.{field}"))?;
    }
    if let Some(authors) = package.get("authors") {
        let authors = authors
            .as_array()
            .ok_or_else(|| TynraError::compile("package.authors must be an array of strings"))?;
        for author in authors {
            if author.as_str().is_none() {
                return Err(TynraError::compile("package.authors must be an array of strings"));
            }
        }
    }
    Ok(())
}

fn validate_module_path(path: &str, field: &str) -> Result<()> {
    let target = Path::new(path);
    if target.is_absolute()
        || target
            .components()
            .any(|component| matches!(component, std::path::Component::ParentDir))
        || !target
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extension.eq_ignore_ascii_case("to"))
    {
        return Err(TynraError::compile(format!("{field} must be a non-escaping Tynra .to source path")));
    }
    Ok(())
}

fn parse_capability_list(value: &TomlValue, field: &str) -> Result<ModuleCapabilities> {
    let values = value
        .as_array()
        .ok_or_else(|| TynraError::compile(format!("{field} must be an array of capability names")))?;
    let names = values
        .iter()
        .map(|value| {
            value
                .as_str()
                .map(ToOwned::to_owned)
                .ok_or_else(|| TynraError::compile(format!("{field} must contain only strings")))
        })
        .collect::<Result<Vec<_>>>()?;
    ModuleCapabilities::from_names(&names)
}

fn parse_modules(value: Option<&TomlValue>) -> Result<HashMap<String, ConfigModule>> {
    let Some(modules) = value else {
        return Ok(HashMap::new());
    };
    let modules = modules
        .as_table()
        .ok_or_else(|| TynraError::compile("Config.toml field \"modules\" must be a table"))?;
    let mut parsed = HashMap::with_capacity(modules.len());
    for (name, entry) in modules {
        let entry = entry
            .as_table()
            .ok_or_else(|| TynraError::compile(format!("modules.{name} must be a table")))?;
        reject_unknown_fields(entry, &["path", "permissions"], &format!("modules.{name}"))?;
        let path = required_string(entry.get("path"), &format!("modules.{name}.path"))?.to_string();
        validate_module_path(&path, &format!("modules.{name}.path"))?;
        let capabilities = entry
            .get("permissions")
            .map(|value| parse_capability_list(value, &format!("modules.{name}.permissions")))
            .transpose()?
            .unwrap_or_else(ModuleCapabilities::none);
        parsed.insert(name.clone(), ConfigModule { path, capabilities });
    }
    Ok(parsed)
}

fn optional_table<'a>(
    value: Option<&'a TomlValue>,
    field: &str,
) -> Result<Option<&'a toml::map::Map<String, TomlValue>>> {
    value
        .map(|value| {
            value
                .as_table()
                .ok_or_else(|| TynraError::compile(format!("Config.toml field {field:?} must be a table")))
        })
        .transpose()
}

fn reject_unknown_fields(table: &toml::map::Map<String, TomlValue>, allowed: &[&str], scope: &str) -> Result<()> {
    if let Some(field) = table.keys().find(|field| !allowed.contains(&field.as_str())) {
        return Err(TynraError::compile(format!("Unknown field {scope}.{field}")));
    }
    Ok(())
}

fn required_string<'a>(value: Option<&'a TomlValue>, field: &str) -> Result<&'a str> {
    value
        .and_then(TomlValue::as_str)
        .ok_or_else(|| TynraError::compile(format!("Config.toml field {field:?} must be a string")))
}

fn optional_string<'a>(value: Option<&'a TomlValue>, field: &str) -> Result<Option<&'a str>> {
    value
        .map(|value| {
            value
                .as_str()
                .ok_or_else(|| TynraError::compile(format!("Config.toml field {field:?} must be a string")))
        })
        .transpose()
}

fn optional_bool(value: Option<&TomlValue>, field: &str) -> Result<Option<bool>> {
    value
        .map(|value| {
            value
                .as_bool()
                .ok_or_else(|| TynraError::compile(format!("Config.toml field {field:?} must be a boolean")))
        })
        .transpose()
}

fn parse_usize(value: &TomlValue, field: &str) -> Result<usize> {
    value
        .as_integer()
        .and_then(|value| usize::try_from(value).ok())
        .ok_or_else(|| TynraError::compile(format!("Config.toml field {field:?} must be a non-negative integer")))
}

fn read_limited(path: &Path, max_bytes: usize, kind: &str) -> Result<Vec<u8>> {
    let bytes = fs::read(path).map_err(|error| TynraError::compile(format!("{kind} read error: {error}")))?;
    if bytes.len() > max_bytes {
        return Err(TynraError::compile(format!("{kind} rejected: byte size limit {max_bytes} exceeded")));
    }
    Ok(bytes)
}
