#!/usr/bin/env python3
from __future__ import annotations

import io
import sys
import tempfile
import unittest
import zipfile
from contextlib import redirect_stdout
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import zip as zip_tool


def run_tool(*args: str) -> int:
    with io.StringIO() as captured:
        with redirect_stdout(captured):
            return zip_tool.main(list(args))


def zip_file_names(archive_path: Path) -> list[str]:
    with zipfile.ZipFile(archive_path) as archive:
        return sorted(info.filename for info in archive.infolist() if not info.is_dir())


class ZipToolTests(unittest.TestCase):
    def test_zip_respects_root_and_nested_gitignore_rules(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp) / "project"
            (root / "src" / "keep").mkdir(parents=True)
            (root / "src" / "ignored").mkdir()
            (root / ".gitignore").write_text("*.log\nbuild/\n", encoding="utf-8")
            (root / "src" / ".gitignore").write_text(
                "ignored/\n!important.log\n", encoding="utf-8"
            )
            (root / "app.py").write_text("print('ok')\n", encoding="utf-8")
            (root / "debug.log").write_text("drop\n", encoding="utf-8")
            (root / "build" / "artifact.txt").parent.mkdir()
            (root / "build" / "artifact.txt").write_text("drop\n", encoding="utf-8")
            (root / "src" / "keep" / "main.rs").write_text("fn main() {}\n", encoding="utf-8")
            (root / "src" / "ignored" / "secret.txt").write_text("drop\n", encoding="utf-8")
            (root / "src" / "important.log").write_text("keep\n", encoding="utf-8")
            out = Path(tmp) / "bundle.zip"

            self.assertEqual(run_tool(str(root), "-o", str(out)), 0)

            self.assertEqual(
                zip_file_names(out),
                [
                    "project/.gitignore",
                    "project/app.py",
                    "project/src/.gitignore",
                    "project/src/important.log",
                    "project/src/keep/main.rs",
                ],
            )

    def test_zipignore_rules_are_loaded_alongside_gitignore_rules(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp) / "project"
            (root / "nested").mkdir(parents=True)
            (root / ".gitignore").write_text("*.tmp\n", encoding="utf-8")
            (root / ".zipignore").write_text("private/\n*.secret\n", encoding="utf-8")
            (root / "nested" / ".zipignore").write_text("*.generated\n", encoding="utf-8")
            (root / "keep.txt").write_text("keep\n", encoding="utf-8")
            (root / "scratch.tmp").write_text("drop\n", encoding="utf-8")
            (root / "token.secret").write_text("drop\n", encoding="utf-8")
            (root / "private" / "key.txt").parent.mkdir()
            (root / "private" / "key.txt").write_text("drop\n", encoding="utf-8")
            (root / "nested" / "view.txt").write_text("keep\n", encoding="utf-8")
            (root / "nested" / "view.generated").write_text("drop\n", encoding="utf-8")
            out = Path(tmp) / "bundle.zip"

            self.assertEqual(run_tool(str(root), "-o", str(out)), 0)

            self.assertEqual(
                zip_file_names(out),
                [
                    "project/.gitignore",
                    "project/.zipignore",
                    "project/keep.txt",
                    "project/nested/.zipignore",
                    "project/nested/view.txt",
                ],
            )

    def test_contents_only_omits_the_project_root_folder(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp) / "source"
            root.mkdir()
            (root / "file.txt").write_text("data\n", encoding="utf-8")
            out = Path(tmp) / "bundle.zip"

            self.assertEqual(run_tool(str(root), "--contents-only", "-o", str(out)), 0)

            self.assertEqual(zip_file_names(out), ["file.txt"])

    def test_default_output_lands_alongside_the_project_root(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp) / "project"
            root.mkdir()
            (root / "file.txt").write_text("data\n", encoding="utf-8")

            self.assertEqual(run_tool(str(root)), 0)

            default_output = Path(tmp) / "project.zip"
            self.assertTrue(default_output.is_file())
            self.assertEqual(zip_file_names(default_output), ["project/file.txt"])

    def test_output_inside_project_directory_is_excluded_from_itself(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp) / "project"
            root.mkdir()
            (root / "file.txt").write_text("data\n", encoding="utf-8")
            out = root / "bundle.zip"

            self.assertEqual(run_tool(str(root), "-o", str(out)), 0)

            self.assertTrue(out.is_file())
            self.assertEqual(zip_file_names(out), ["project/file.txt"])


if __name__ == "__main__":
    unittest.main()
