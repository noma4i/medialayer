#!/usr/bin/env bash
# One registry of invariant numbers. Every inv_<area>_NN test of Rust, Swift, Kotlin and shell has one INV-<AREA>-NN row in
# specs/invariants.md, every REQUIRED row has a test, a row names only platforms that have the test, no ID or promise text
# repeats inside one area, and every registry row has a status. The specs folder is not in git: without it the check
# prints why it is skipped and passes, so brick and CI are not broken.
set -euo pipefail

root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)"
specs="${MEDIALAYER_SPECS:-}"
if [ -z "$specs" ] && [ -d "$root/specs" ]; then
  specs="$root/specs"
fi
if [ -z "$specs" ]; then
  common="$(git -C "$root" rev-parse --git-common-dir 2>/dev/null || true)"
  if [ -n "$common" ] && [ -d "$(cd -- "$root" && cd -- "$common/.." && pwd -P)/specs" ]; then
    specs="$(cd -- "$root" && cd -- "$common/.." && pwd -P)/specs"
  fi
fi
if [ -n "${MEDIALAYER_SPECS:-}" ] && [ ! -f "$specs/invariants.md" ]; then
  echo "check_invariants: MEDIALAYER_SPECS=$specs has no invariants.md"
  exit 1
fi
if [ -z "$specs" ] || [ ! -f "$specs/invariants.md" ]; then
  echo "check_invariants: skipped, no specs folder (set MEDIALAYER_SPECS or keep specs/ next to the repository)"
  exit 0
fi

python3 - "$root" "$specs" <<'PY'
import collections
import glob
import re
import sys
from pathlib import Path

root, specs = Path(sys.argv[1]), Path(sys.argv[2])
sources = [("core/**/*.rs", "Rust"), ("gen/**/*.rs", "Rust"), ("MediaLayer/**/*.swift", "Swift"),
           ("kotlin/**/*.kt", "Kotlin"), ("scripts/*.sh", "Shell")]
# A test is a declaration (fn, fun, func, shell function), not a mention in a comment or a call. A combined name
# inv_<area>_NN_MM_* counts every number.
declaration = re.compile(r"^\s*(?:(?:(?:pub(?:\([a-z]+\))?|async|private|internal|public|override|static|@Test)\s+)*"
                         r"(?:fn|fun|func)\s+`?|function\s+)(inv_[a-z]+_\d\w*)|^\s*(inv_[a-z]+_\d\w*)\s*\(\)")
numbered = re.compile(r"inv_([a-z]+)((?:_\d{1,3}(?![0-9]))+)")


def declared(text, platform):
    found = set()
    for line in text.split("\n"):
        if line.lstrip().startswith(("//", "#", "*", "/*")):
            continue
        match = declaration.match(line)
        if not match or (match.group(2) and platform != "Shell"):
            continue
        for area, numbers in numbered.findall(match.group(1) or match.group(2)):
            for number in numbers.split("_")[1:]:
                found.add((area.upper(), int(number)))
    return found


statuses = {"REQUIRED", "UNBUILT", "OPEN", "REPLACED"}
row_pattern = re.compile(r"^\| INV-([A-Z0-9]+)-(\d+) \|")


def registry_row(line):
    """('skip', None) for a line that is no registry row, ('row', cells), or ('short', cells) for a malformed one."""
    if not row_pattern.match(line):
        return "skip", None
    cells = [cell.strip() for cell in re.split(r"(?<!\\)\|", line)[1:-1]]
    if len(cells) >= 8:
        return "row", cells
    if len(cells) > 1 and cells[1] in statuses:
        return "short", cells
    return "skip", None  # a row of the mutation table or of the old rule table


def self_test():
    cases = [
        (declared("// fn inv_api_40_comment_only\n/// inv_api_41_doc mention\n", "Rust"), set()),
        (declared("    fn inv_api_40_valid() {}\n    async fn inv_api_41_x() {}\n", "Rust"), {("API", 40), ("API", 41)}),
        (declared("    fun `inv_api_42_x`() {}\n  @Test func inv_api_43_y() {}\n", "Kotlin"), {("API", 42), ("API", 43)}),
        (declared("fn inv_source_02_03_combined() {}\n", "Rust"), {("SOURCE", 2), ("SOURCE", 3)}),
        (declared("inv_build_01_x() {\n}\ninv_build_02_x\nrun inv_build_03_x\n", "Shell"), {("BUILD", 1)}),
        (declared("function inv_build_04_x {\n", "Shell"), {("BUILD", 4)}),
        (declared("fn inv_pool_01_inv_call_09_x() {}\n", "Rust"), {("POOL", 1), ("CALL", 9)}),
        (declared("inv_build_05_x() {\n", "Rust"), set()),
        (registry_row("| INV-API-40 | REQUIRED | a | b | Rust `inv_api_40_*` | I |")[0], "short"),
        (registry_row("| INV-API-40 | REQUIRED | a | b | c | I | d | e |")[0], "row"),
        (registry_row("| INV-CACHE-01 | Check broke | `cache/x.rs` | test |")[0], "skip"),
        (registry_row("| INV-API-40, 41 | REQUIRED | a |")[0], "skip"),
    ]
    bad = [index for index, (got, want) in enumerate(cases) if got != want]
    if bad:
        print(f"check_invariants: self test failed, case(s) {bad}")
        sys.exit(1)


self_test()
tests = collections.defaultdict(set)
for pattern, platform in sources:
    for path in glob.glob(str(root / pattern), recursive=True):
        if "/build/" in path or "/target" in path or path.endswith("check_invariants.sh"):
            continue
        for key in declared(Path(path).read_text(errors="ignore"), platform):
            tests[key].add(platform)

rows = collections.defaultdict(list)
problems = []
for path in sorted(specs.glob("*.md")):
    for number, line in enumerate(path.read_text().split("\n"), 1):
        kind, cells = registry_row(line)
        if kind == "skip":
            continue
        match = row_pattern.match(line)
        key = (match.group(1), int(match.group(2)))
        if kind == "short":
            problems.append(f"{path}:{number}: INV-{key[0]}-{key[1]:02d} has {len(cells)} columns, a registry row needs 8")
            continue
        rows[key].append((path.name, number, cells))
        if cells[1] not in statuses:
            problems.append(f"{path.name}:{number}: INV-{key[0]}-{key[1]:02d} has no status in the second column")

for key, found in sorted(rows.items()):
    label = f"INV-{key[0]}-{key[1]:02d}"
    if len(found) > 1:
        problems.append(f"{label}: {len(found)} registry rows ({', '.join(f'{n}:{l}' for n, l, _ in found)}), one source only")
    name, number, cells = found[0]
    present = tests.get(key, set())
    if cells[1] == "REQUIRED" and not present:
        problems.append(f"{name}:{number}: {label} is REQUIRED and no test is named inv_{key[0].lower()}_{key[1]:02d}_*")
    for platform, named in re.findall(r"(Rust|Swift|Kotlin)\s+`inv_([a-z]+_\d+)", cells[4]):
        area, count = named.split("_")
        if (area.upper(), int(count)) == key and platform not in present:
            problems.append(f"{name}:{number}: {label} names a {platform} test and {platform} has none")

for key in sorted(tests):
    if key not in rows:
        problems.append(f"inv_{key[0].lower()}_{key[1]:02d}_* ({', '.join(sorted(tests[key]))}) has no INV-{key[0]}-{key[1]:02d} row in the specs")

promises = collections.defaultdict(list)
for key, found in rows.items():
    text = re.sub(r"[^a-z0-9]+", " ", found[0][2][2].lower()).strip()
    if len(text) > 25 and found[0][2][1] != "REPLACED":
        promises[(key[0], text)].append(key[1])
for (area, _), numbers in sorted(promises.items()):
    if len(numbers) > 1:
        problems.append(f"INV-{area}: numbers {', '.join(f'{n:02d}' for n in sorted(numbers))} state one promise, one row per promise")

if problems:
    print("\n".join(problems))
    print(f"check_invariants: {len(problems)} problem(s)")
    sys.exit(1)
print(f"check_invariants: {len(rows)} rows, {len(tests)} numbered tests, one registry")
PY
