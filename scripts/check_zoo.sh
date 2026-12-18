#!/usr/bin/env bash
set -euo pipefail

root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)"
python3 - "$root" <<'PY'
import hashlib
import os
import re
import subprocess
import sys
from collections import defaultdict
from pathlib import Path

root = Path(sys.argv[1])
source = root / "core" / "src"
allowlist_path = root / "scripts" / "zoo_allowlist.txt"
allowed = {}
if allowlist_path.exists():
    for line in allowlist_path.read_text().splitlines():
        body, _, reason = line.partition("#")
        body = body.strip()
        if body:
            allowed[body] = reason.strip()
            if not reason.strip():
                print(f"zoo allowlist entry without a reason: {body}")
                sys.exit(1)

TEST_FILE = re.compile(r"(_tests\.rs$|/tests?/|test_support\.rs$|test_client\.rs$|/mock\w*\.rs$|memory_store\.rs$|^seeded\.rs$|hardening_tests/)")
files = sorted(source.rglob("*.rs"))


def rel(path):
    return str(path.relative_to(source))


def is_test(path):
    return bool(TEST_FILE.search(rel(path)))


def strip_comments(text):
    return re.sub(r"//[^\n]*", "", text)


production = [path for path in files if not is_test(path)]
raw_texts = {path: path.read_text() for path in files}
texts = {path: strip_comments(text) for path, text in raw_texts.items()}
findings = []

# Z1 duplicate public type names in production code.
definitions = defaultdict(list)
declaration = re.compile(r"^\s*pub(?:\([a-z]+\))? (?:struct|enum|trait|type) ([A-Z][A-Za-z0-9]*)", re.M)
for path in production:
    for name in declaration.findall(texts[path]):
        definitions[name].append(rel(path))
for name, places in sorted(definitions.items()):
    if len(places) > 1 and f"type {name}" not in allowed:
        findings.append(f"Z1 type {name} is defined in {len(places)} places: {', '.join(sorted(places))}")

# Z2 banned suffix and prefix words in declared names of production code, and in file names.
BANNED = ["manager", "service", "handler", "helper", "util", "provider", "wrapper", "engine", "processor", "coordinator", "factory"]
named = re.compile(r"\b(?:struct|enum|trait|type|fn|const|static|mod|let|impl)\s+(?:mut\s+)?([A-Za-z_][A-Za-z0-9_]*)")


def words(identifier):
    snake = re.sub(r"(?<=[a-z0-9])(?=[A-Z])", "_", identifier).lower()
    return set(snake.split("_"))


for path in production:
    seen = set()
    for name in named.findall(texts[path]):
        hit = words(name) & set(BANNED)
        if hit and name not in seen and f"name {name}" not in allowed:
            seen.add(name)
            findings.append(f"Z2 name {name} in {rel(path)} carries the banned word {sorted(hit)[0]}")
    for part in rel(path).replace(".rs", "").split("/"):
        hit = words(part) & set(BANNED)
        if hit and f"name {part}" not in allowed:
            findings.append(f"Z2 file or module name {part} in {rel(path)} carries the banned word {sorted(hit)[0]}")

# Z3 duplicated lists, constants and function bodies.
string_list = re.compile(r"\[\s*((?:\"[^\"\\]*\"\s*,\s*){3,}\"[^\"\\]*\"\s*,?)\s*\]")
lists = defaultdict(set)
for path in production:
    for match in string_list.findall(texts[path]):
        items = frozenset(re.findall(r"\"([^\"\\]*)\"", match))
        lists[items].add(rel(path))
for items, places in lists.items():
    if len(places) > 1 and f"list {'|'.join(sorted(items))}" not in allowed:
        findings.append(f"Z3 the list {sorted(items)} is written in {len(places)} files: {', '.join(sorted(places))}")

constant = re.compile(r"^\s*(?:pub(?:\([a-z]+\))? )?const ([A-Z][A-Z0-9_]*): [^=]+= ([^;]+);", re.M)
constants = defaultdict(set)
for path in production:
    for name, value in constant.findall(texts[path]):
        constants[(name, " ".join(value.split()))].add(rel(path))
for (name, value), places in sorted(constants.items()):
    if len(places) > 1 and f"const {name}" not in allowed:
        findings.append(f"Z3 the constant {name} = {value} is written in {len(places)} files: {', '.join(sorted(places))}")

function = re.compile(r"^(\s*)(?:pub(?:\([a-z]+\))? )?(?:async )?fn ([a-z_][a-z0-9_]*)[^\n]*\{\n(.*?)^\1\}", re.M | re.S)
bodies = defaultdict(set)
for path in files:
    for _, name, body in function.findall(texts[path]):
        if name == "from":
            continue
        lines = [line.strip() for line in body.splitlines() if line.strip()]
        if len(lines) >= 5:
            digest = hashlib.sha1("\n".join(lines).encode()).hexdigest()
            bodies[digest].add((name, rel(path)))
for places in bodies.values():
    names = sorted(places)
    if len({path for _, path in names}) > 1 and f"body {names[0][0]}" not in allowed:
        findings.append("Z3 the same function body in several files: " + ", ".join(f"{name} ({path})" for name, path in names))

generators = [rel(path) for path in files if "6364136223846793005" in texts[path] or "0x9e37_79b9" in texts[path].lower() and rel(path) != "seeded.rs"]
if generators and "generator" not in allowed:
    findings.append(f"Z3 a hand-written random generator outside seeded.rs: {', '.join(generators)}")

# Z4 background tasks need an owner: AbortOnDrop, the proxy task set, a JoinSet, an awaited call, or a counted allowlist entry.
spawn = re.compile(r"(?:\btokio::spawn|\.spawn|\bspawn_blocking|\.spawn_blocking)\(")
OWNED_BY = ("AbortOnDrop::new(", "tasks.spawn(", "connections.spawn(", "set.spawn(")


def block_end(text, start):
    depth = 0
    for index in range(start, len(text)):
        if text[index] == "{":
            depth += 1
        elif text[index] == "}":
            depth -= 1
            if depth == 0:
                return index + 1
    return len(text)


join_set_fields = defaultdict(set)
for text in texts.values():
    for match in re.finditer(r"\bstruct\s+(\w+)\s*\{", text):
        body = text[match.end():block_end(text, match.end() - 1)]
        join_set_fields[match.group(1)].update(re.findall(r"\b(\w+)\s*:\s*(?:\w+::)*JoinSet\s*<", body))


def statement_end(text, start):
    depth = 0
    for index in range(start, len(text)):
        if text[index] == "(":
            depth += 1
        elif text[index] == ")":
            depth -= 1
            if depth == 0:
                return index + 1
    return len(text)


def statement_start(text, position):
    for index in range(position - 1, -1, -1):
        if text[index] in ";{}":
            return index + 1
    return 0


unowned = defaultdict(int)
sites = defaultdict(list)
for path in production:
    text = texts[path]
    implementations = [(match.end(), block_end(text, match.end() - 1), match.group(1))
                       for match in re.finditer(r"\bimpl\s+(\w+)\s*\{", text)]
    for match in spawn.finditer(text):
        begin = statement_start(text, match.start())
        end = statement_end(text, match.end() - 1)
        statement = text[begin: end]
        receiver = re.search(r"\bself\.(\w+)\s*$", text[begin:match.start()])
        if receiver and any(start <= match.start() < stop and receiver.group(1) in join_set_fields[name]
                            for start, stop, name in implementations):
            continue
        if any(owner in statement for owner in OWNED_BY):
            continue
        if text[end: end + 60].lstrip().startswith(".await"):
            continue
        binding = re.match(r"\s*let (?:mut )?(\w+) =", statement)
        if binding and re.search(r"(?:AbortOnDrop::new\(\s*" + binding.group(1) + r"\s*\)|\b" + binding.group(1) + r"\.abort\(\))", text[end: end + 800]):
            continue
        unowned[rel(path)] += 1
        sites[rel(path)].append(text.count("\n", 0, match.start()) + 1)
for path, count in sorted(unowned.items()):
    allowed_count = None
    for key in allowed:
        parts = key.split()
        if parts[:2] == ["spawn", path]:
            allowed_count = int(parts[2])
    if allowed_count is None:
        findings.append(f"Z4 {path} starts {count} task(s) with no owner at lines {sites[path]} (AbortOnDrop, proxy task set, JoinSet, awaited call or allowlist entry)")
    elif count > allowed_count:
        findings.append(f"Z4 {path} starts {count} unowned tasks, the allowlist grants {allowed_count}")
for key in allowed:
    parts = key.split()
    if parts[0] == "spawn" and unowned.get(parts[1], 0) < int(parts[2]):
        findings.append(f"Z4 the allowlist grants {parts[2]} unowned tasks to {parts[1]} but it starts {unowned.get(parts[1], 0)}: lower the entry")

# Z5 temporary and print code in production. trace.rs is the ML_TRACE sink and prints by design.
for path in production:
    if rel(path) == "trace.rs":
        continue
    text = raw_texts[path]
    for number, line in enumerate(text.splitlines(), 1):
        if "TEMPORARY" in line or re.search(r"\b(?:dbg|println|eprintln)!\(", strip_comments(line)):
            findings.append(f"Z5 {rel(path)}:{number} temporary or print code in production")

# Z6 repeating timers and sleeps in the wrappers (INV-IDLE-05): each one needs an allowlist entry `periodic <path> <count>` with its period and owner.
PERIODIC = {
    ".swift": re.compile(r"addPeriodicTimeObserver|scheduledTimer|Timer\.publish|Task\.sleep|\basyncAfter\(|\.sleep\(until:"),
    ".kt": re.compile(r"postDelayed|\.postAtTime\(|(?<![.\w])delay\(|kotlinx\.coroutines\.delay\(|scheduleAtFixedRate|fixedRateTimer"),
}
# Fixtures: both delay forms, asyncAfter and clock.sleep(until:) match; an import, a delegated clock.sleep(5) and a function named delay do not.
for suffix, text, expected in [
    (".kt", "kotlinx.coroutines.delay(5)\ndelay(5)", 2),
    (".kt", "import kotlinx.coroutines.delay\nruntime.clock.sleep(5)", 0),
    (".kt", "main.postAtTime(timer, 5)", 1),
    (".swift", "try? await clock.sleep(until: start)\nqueue.asyncAfter(deadline: now)", 2),
    (".swift", "try await clock.sleep(milliseconds: 5)\nstatic func delay(source: S)", 0),
]:
    if len(PERIODIC[suffix].findall(text)) != expected:
        findings.append(f"Z6 fixture check failed for {suffix}: {text!r} must match {expected} call(s)")
wrapper_roots = [root / "MediaLayer" / "Sources", root / "kotlin" / "src" / "main", root / "kotlin" / "ui" / "src" / "main"]
periodic = {}
wrapper_texts = {}
for base in wrapper_roots:
    for path in sorted(base.rglob("*")) if base.exists() else []:
        if path.suffix not in (".swift", ".kt"):
            continue
        wrapper_texts[path] = strip_comments(path.read_text())
        count = len(PERIODIC[path.suffix].findall(wrapper_texts[path]))
        if count:
            periodic[str(path.relative_to(root))] = count
for path, count in sorted(periodic.items()):
    granted = next((int(key.split()[2]) for key in allowed if key.split()[:2] == ["periodic", path]), 0)
    if count != granted:
        findings.append(f"Z6 {path} has {count} repeating timer or sleep call(s), the allowlist grants {granted}")
for key in allowed:
    parts = key.split()
    if parts[0] == "periodic" and parts[1] not in periodic:
        findings.append(f"Z6 the allowlist grants {parts[2]} timers to {parts[1]} but it has none: remove the entry")

# Z11 a native free function never repeats across files: same name and identical normalized body of 40+ characters in production Swift and Kotlin.
FREE_FUNCTION = {
    ".swift": re.compile(r"^(?:(?:private|fileprivate|internal|public)\s+)?func\s+(\w+)", re.M),
    ".kt": re.compile(r"^(?:(?:private|internal|public|inline|suspend)\s+)*fun\s+(?:<[^>]*>\s*)?(?:[\w.<>?]+\.)?(\w+)\s*\(", re.M),
}
GENERATED = {"medialayer.swift", "medialayer.kt"}


def free_function_bodies(suffix, text):
    found = []
    for match in FREE_FUNCTION[suffix].finditer(text):
        brace = text.find("{", match.end())
        line_end = text.find("\n", match.end())
        if brace < 0 or (suffix == ".kt" and 0 <= line_end < brace and "=" in text[match.end(): line_end]):
            end = text.find("\n\n", match.end())
            body = text[match.end(): end if end >= 0 else len(text)]
        else:
            body = text[match.end(): block_end(text, brace)]
        found.append((match.group(1), re.sub(r"\s+", "", body)))
    return found


def duplicate_functions(sources):
    seen = defaultdict(set)
    for place, suffix, text in sources:
        for name, body in free_function_bodies(suffix, text):
            if len(body) >= 40:
                seen[(name, body)].add(place)
    return {key[0]: sorted(places) for key, places in seen.items() if len(places) > 1}


FIXTURE_A = "private fun onWhite(a: Int): Int {\n  val b = a + 1\n  val d = b * 2 + a - 3 + b\n  return d * d + b - a + 17 * b\n}\n"
FIXTURE_B = "private fun onWhite(a: Int): Int {\n  val c = a - 1\n  val e = c * 5 + a + 3 + c + c\n  return e * e - c + a - 19 * c\n}\n"
FIXTURE_S = "func clamp(_ v: Int) -> Int {\n  let low = max(0, min(v, 100)) + 1000\n  return low * low + max(v, 7) - min(v, 3)\n}\n"
if (duplicate_functions([("A.kt", ".kt", FIXTURE_A), ("B.kt", ".kt", FIXTURE_A)]) != {"onWhite": ["A.kt", "B.kt"]}
        or duplicate_functions([("A.kt", ".kt", FIXTURE_A), ("B.kt", ".kt", FIXTURE_B)])
        or duplicate_functions([("A.swift", ".swift", FIXTURE_S), ("B.swift", ".swift", FIXTURE_S)]) != {"clamp": ["A.swift", "B.swift"]}):
    findings.append("Z11 fixture check failed: identical free functions must match, distinct bodies must not")
native_sources = [(str(path.relative_to(root)), path.suffix, text) for path, text in wrapper_texts.items() if path.name not in GENERATED]
for name, places in sorted(duplicate_functions(native_sources).items()):
    findings.append(f"Z11 free function {name} has the same body in {len(places)} files: {', '.join(places)}")

# Z7 the playback readahead belongs to the core: no buffer length in the wrappers, no second buffer policy in config.
DEAD_BUFFER_NAMES = ["warmBuffer", "coldBuffer", "buffer_seconds", "low_buffer_seconds", "bufferSeconds"]
wrapper_files = [*(root / "MediaLayer" / "Sources").rglob("*.swift"), *(root / "kotlin").glob("**/src/main/**/*.kt")]
for path in [*production, *wrapper_files]:
    if path in texts:
        text = texts[path]
    elif path in wrapper_texts:
        text = wrapper_texts[path]
    else:
        text = strip_comments(path.read_text())
    place = rel(path) if path in production else str(path.relative_to(root))
    for name in DEAD_BUFFER_NAMES:
        if re.search(rf"\b{name}\b", text):
            findings.append(f"Z7 {place} names {name}: the readahead comes from the core (set_readahead), a buffer policy in config or a wrapper is a second copy")
    if path in wrapper_files and re.search(r"preferredForwardBufferDuration\s*=\s*[0-9]|setBufferDurationsMs\([^)]*\b[0-9]", text):
        findings.append(f"Z7 {place} sets a buffer length by a literal: only the core hint may set it")

# Z8 a phone library never panics on the environment: a production panic call needs `panic:<file>:<fragment>` in the allowlist with the reason it cannot fail.
PANIC_CALL = re.compile(r"\.(?:expect|unwrap)\(|\b(?:panic|unreachable|todo|unimplemented)!\(")
test_gated = set()
for path in files:
    for gated in re.finditer(r"#\[cfg\(test\)\]\s*(?:pub(?:\([a-z]+\))?\s+)?mod\s+(\w+)\s*;", texts[path]):
        base = path.parent if path.name in ("mod.rs", "lib.rs") else path.parent / path.stem
        test_gated.update(candidate for candidate in (base / f"{gated.group(1)}.rs", base / gated.group(1) / "mod.rs") if candidate.exists())
panic_allowed = [entry[len("panic:"):].split(":", 1) for entry in allowed if entry.startswith("panic:")]
panic_used = set()
for path in files:
    if is_test(path) or path in test_gated:
        continue
    body = texts[path]
    inline_tests = re.search(r"#\[cfg\(test\)\]\s*mod\s+\w+\s*\{", body)
    for number, line in enumerate((body[: inline_tests.start()] if inline_tests else body).splitlines(), 1):
        granted = [entry for entry in panic_allowed if entry[0] == rel(path) and entry[1] in line]
        panic_used.update(map(tuple, granted))
        covered = [span for entry in granted for span in (match.span() for match in re.finditer(re.escape(entry[1]), line))]
        for call in PANIC_CALL.finditer(line):
            if not any(start <= call.end() - 1 < end for start, end in covered):
                findings.append(f"Z8 a phone library never panics on the environment, return an error or a degraded answer: {rel(path)}:{number}: {line.strip()}")
                break
for entry in panic_allowed:
    if tuple(entry) not in panic_used:
        findings.append(f"Z8 the allowlist grants a panic call to {entry[0]} matching `{entry[1]}` but the code has none: remove the entry")

# Z9 a script never decides membership through a pipe into an early-exit reader: under pipefail the producer gets SIGPIPE and a present name reads as absent. Read a file instead.
EARLY_EXIT = re.compile(r"\|\s*(?:grep|egrep|rg)\s+(?:-[A-Za-z]*q|-m ?\d+|--max-count)")
for path in sorted((root / "scripts").glob("*.sh")):
    for number, line in enumerate(path.read_text().splitlines(), 1):
        if not line.lstrip().startswith("#") and EARLY_EXIT.search(line):
            findings.append(f"Z9 {path.relative_to(root)}:{number} pipes into an early-exit grep, read from a file: {line.strip()}")

# Z10 every component of a tracked or untracked non-ignored path is [A-Za-z0-9_.-]+.
PATH_COMPONENT = re.compile(rb"[A-Za-z0-9_.-]+")
listed = subprocess.run(["git", "-C", str(root), "ls-files", "-z", "--cached", "--others", "--exclude-standard"], check=True, capture_output=True).stdout
for raw in sorted(set(listed.split(b"\0"))):
    if raw and os.path.lexists(os.path.join(bytes(root), raw)) and not all(PATH_COMPONENT.fullmatch(part) for part in raw.split(b"/")):
        findings.append(f"Z10 path component outside [A-Za-z0-9_.-]: {raw.decode(errors='backslashreplace')}")

if findings:
    print("zoo check found", len(findings), "problem(s):")
    for finding in findings:
        print(" -", finding)
    sys.exit(1)
print("zoo check: clean")
PY
