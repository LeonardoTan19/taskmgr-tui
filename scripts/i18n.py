"""Sort, check and create translation files."""
import argparse
import json
from pathlib import Path
import re
from tempfile import TemporaryDirectory
import tomllib

SRC = Path(__file__).resolve().parents[1] / "src"


def sort_locale(source):
    original = tomllib.loads(source)
    sections = {}
    comments = []
    entries = None
    for number, line in enumerate(source.split("\n"), 1):
        if not line.strip():
            continue
        if line.lstrip().startswith("#"):
            comments.append(line)
            continue

        # Keep preceding comments and inline comments with the line they describe.
        block = "\n".join([*comments, line])
        comments.clear()
        header = re.fullmatch(r"\[([\w.-]+)\]\s*(?:#.*)?", line)
        if header:
            entries = []
            sections[header[1]] = (block, entries)
            continue
        if entries is None:
            raise ValueError(f"line {number}: expected a [section]")
        item = tomllib.loads(line)
        if len(item) != 1:
            raise ValueError(f"line {number}: expected a single-line translation")
        (key, value), = item.items()
        if not isinstance(value, str):
            raise ValueError(f"line {number}: expected a string for {key}")
        entries.append((key, block))

    blocks = []
    for name in sorted(sections):
        heading, entries = sections[name]
        blocks.append("\n".join([heading, *(line for _, line in sorted(entries))]))
    if comments:
        blocks.append("\n".join(comments))
    result = "\n\n".join(blocks) + "\n"
    if tomllib.loads(result) != original:
        raise ValueError("sorting would change translations")
    # A quoted dotted key and a nested table can yield the same runtime path.
    layout = {(name, key) for name, (_, rows) in sections.items() for key, _ in rows}
    return result, layout


# Keys also appear in macro arguments, match arms and errors passed to tr later.
# Read whole string literals, skipping comments and test-only items.
RUST_TOKEN = re.compile(
    r'//[^\n]*|/\*.*?\*/|r(?P<hashes>#*)"(?P<raw>.*?)"(?P=hashes)'
    r'|"(?:[^"\\]|\\.)*"|\x27(?:[^\x27\\]|\\.)\x27'
    r'|#\[\s*(?:cfg\(test\)|test)\s*\]|[{};]',
    re.DOTALL,
)


def rust_keys(source):
    skipping = False
    depth = 0
    for match in RUST_TOKEN.finditer(source):
        token = match[0]
        if token.startswith("#["):
            skipping = True
        elif skipping:
            if token == "{":
                depth += 1
            elif token == "}":
                depth -= 1
                skipping = depth > 0
            elif token == ";" and not depth:
                skipping = False
        elif token.startswith('"'):
            yield token[1:-1]
        elif token.startswith('r'):
            yield match["raw"]


def settings_keys(table, prefix=""):
    for name, value in table.items():
        path = prefix + name
        if isinstance(value, dict):
            yield f"settings.groups.{path}"
            yield from settings_keys(value, path + ".")
        else:
            yield f"settings.fields.{path}"


def unused_keys(src, layout):
    defaults = tomllib.loads((src / "config/default.toml").read_text(encoding="utf-8"))
    used = set(settings_keys(defaults))
    for path in src.rglob("*.rs"):
        if path.name != "tests.rs" and "tests" not in path.relative_to(src).parts:
            used.update(rust_keys(path.read_text(encoding="utf-8")))
    return sorted({f"{section}.{key}" for section, key in layout} - used)


def new_locale(src, tag, name):
    if not re.fullmatch(r"[a-z]{2,3}(?:-[A-Z][a-z]{3})?(?:-(?:[A-Z]{2}|[0-9]{3}))?", tag):
        raise ValueError("expected a language tag such as fr, fr-FR or zh-Hant-TW")
    if not name.strip() or not name.isprintable():
        raise ValueError("expected a non-empty native language name")

    registry = src / "common/locales.rs"
    original = registry.read_text(encoding="utf-8")
    block = re.search(r"^locales! \{\n(.*?)^\}", original, re.M | re.S)
    if not block:
        raise ValueError(f"cannot find locales! in {registry}")
    if re.search(rf'^\s*"{tag}"\s*=>', block[1], re.M | re.I):
        raise ValueError(f"{tag} is already registered")
    # Append to preserve language cycling and regional fallback order.
    entry = f'    "{tag}" => {json.dumps(name.strip(), ensure_ascii=False)},\n'
    updated = original[:block.end(1)] + entry + original[block.end(1):]

    locales = src / "locales"
    source = (locales / "en-US.toml").read_text(encoding="utf-8")
    template, _ = sort_locale(source)
    template = re.sub(r"^(?=[^\s#\[])", "# TODO: translate\n", template, flags=re.M)
    target = locales / f"{tag}.toml"
    with TemporaryDirectory(dir=registry.parent) as directory:
        staged = Path(directory) / registry.name
        staged.write_text(updated, encoding="utf-8")
        output = target.open("x", encoding="utf-8")
        try:
            with output:
                output.write(template)
            staged.replace(registry)
        except OSError:
            target.unlink()
            raise
    print(f"Registered {tag}. Translate the TODO entries in {target}.")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--check", action="store_true", help="check ordering, layout and unused keys")
    mode.add_argument("--unused", action="store_true", help="report unused translation keys")
    mode.add_argument("--new", nargs=2, metavar=("TAG", "NAME"), help="create and register a locale")
    args = parser.parse_args()
    if args.new:
        try:
            new_locale(SRC, *args.new)
        except (ValueError, OSError) as error:
            parser.error(str(error))
        return 0

    changes = {}
    reference = None
    all_keys = set()
    for path in sorted((SRC / "locales").glob("*.toml")):
        source = path.read_text(encoding="utf-8")
        try:
            result, layout = sort_locale(source)
        except ValueError as error:
            parser.error(f"{path.name}: {error}")
        if reference is None:
            reference = path, layout
        baseline, expected = reference
        all_keys.update(layout)
        if args.check and layout != expected:
            section, key = min(layout ^ expected)
            owner = path if (section, key) in layout else baseline
            parser.error(
                f"{baseline.name} and {path.name} differ: "
                f"[{section}] {key} only in {owner.name}"
            )
        if source != result:
            changes[path] = result

    if reference is None:
        parser.error("no locale files found")
    unused = []
    if args.check or args.unused:
        unused = unused_keys(SRC, all_keys)
        for key in unused:
            print(f"Unused translation: {key}")
        if args.unused:
            if not unused:
                print("No unused translation keys found.")
            return int(bool(unused))

    for path, result in changes.items():
        if args.check:
            print(f"{path.name} needs sorting. Run python3 scripts/i18n.py")
        else:
            path.write_text(result, encoding="utf-8")
            print(f"Sorted {path.name}")
    return int(args.check and bool(changes or unused))


if __name__ == "__main__":
    raise SystemExit(main())
