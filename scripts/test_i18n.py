"""Exercise the locale CLI in a disposable source tree."""
from pathlib import Path
import shutil
import subprocess
import sys
from tempfile import TemporaryDirectory
import tomllib
import unittest


class LocaleTests(unittest.TestCase):
    def setUp(self):
        temp = TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        root = Path(temp.name)
        self.script = root / "scripts/i18n.py"
        self.script.parent.mkdir()
        shutil.copyfile(Path(__file__).with_name(self.script.name), self.script)
        self.src = root / "src"
        for subdir in ("locales", "common", "config"):
            (self.src / subdir).mkdir(parents=True)
        self.registry = self.src / "common/locales.rs"
        self.registry.write_text('locales! {\n    "en-US" => "English",\n}\n', encoding="utf-8")
        self.base = self.src / "locales/en-US.toml"
        self.base.write_text('[app]\nhello = " Hello %{name} "\n', encoding="utf-8")
        (self.src / "config/default.toml").write_text('[ui]\ntheme = "auto"\n', encoding="utf-8")
        (self.src / "lib.rs").write_text('msg!("app.hello", name = user);', encoding="utf-8")

    def cli(self, *args, code=0):
        result = subprocess.run(
            [sys.executable, self.script, *args], capture_output=True, encoding="utf-8"
        )
        self.assertEqual(result.returncode, code, result.stdout + result.stderr)
        return result.stdout

    def test_template_is_registered_and_keeps_formatting(self):
        self.cli("--new", "fr-FR", "Français")
        template = (self.src / "locales/fr-FR.toml").read_text(encoding="utf-8")
        self.assertIn("# TODO", template)
        self.assertEqual(tomllib.loads(template)["app"]["hello"], " Hello %{name} ")
        self.assertIn('"fr-FR" => "Français",', self.registry.read_text(encoding="utf-8"))
        self.cli("--check")
        self.cli("--new", "fr-FR", "Duplicate", code=2)

    def test_rejects_invalid_tags_and_existing_files(self):
        before = self.registry.read_bytes()
        target = self.src / "locales/de-DE.toml"
        target.write_bytes(b"existing")
        self.cli("--new", "../outside", "Invalid", code=2)
        self.cli("--new", "de-DE", "Deutsch", code=2)
        self.assertEqual(target.read_bytes(), b"existing")
        self.assertEqual(self.registry.read_bytes(), before)

    def test_dynamic_labels_and_nonproduction_references(self):
        self.base.write_text(
            '[app]\ncomment = "A"\nhello = "B"\ntest = "C"\n'
            '\n[settings.fields.ui]\nobsolete = "Old"\ntheme = "Theme"\n'
            '\n[settings.groups]\nui = "Interface"\n', encoding="utf-8"
        )
        (self.src / "lib.rs").write_text(
            '// "app.comment"\n#[cfg(test)] mod tests { fn demo() { tr("app.test"); } }\n'
            'register!(r#"app.hello"#);', encoding="utf-8"
        )
        before = self.base.read_bytes()
        for option in ("--unused", "--check"):
            self.assertEqual(self.cli(option, code=1).splitlines(), [
                "Unused translation: app.comment",
                "Unused translation: app.test",
                "Unused translation: settings.fields.ui.obsolete",
            ])
        self.assertEqual(self.base.read_bytes(), before)


if __name__ == "__main__":
    unittest.main()
