#!/usr/bin/env python3
"""Offline lint for GitLab CI YAML: spec inputs, YAML 1.1 scalars, multi-project triggers, runner tags, SemVer tags.

    python3 -I gl_lint.py spec   FILE...         GL-INPUT-01, -02, -03, -05, -06; GL-COMP-07 (the rules input default)
    python3 -I gl_lint.py vars   FILE...         GL-FLOW-18: variables values and script items that YAML 1.1 reads differently
    python3 -I gl_lint.py vars --merged JSON...  GL-GATE-17: unquoted variables values in CI Lint merged_yaml (JSON from the lint API)
    python3 -I gl_lint.py trig   FILE...         GL-SEC-13: a multi-project trigger job whose inherit:variables is not false
    python3 -I gl_lint.py tags   FILE...         GL-SEC-20: a job with no tags: in a file whose default: has none
    python3 -I gl_lint.py semver FILE...         GL-CAT-06: the SEMVER_TAG pattern must accept and reject the listed tags
    python3 -I gl_lint.py --self-test

Reads YAML with a small built-in subset reader (block maps and sequences, one-line flow collections,
quoted scalars, | and > block scalars, !reference tags, --- document splits), so it needs no PyYAML.
Prints one FILE:LINE: finding per line and nothing on a clean run. Exit 0 clean, 1 findings,
2 usage error or a file it did not read. A file it cannot read prints `did not run: FILE: reason`:
an anchor, alias or merge key (anchor or alias), a multi-line plain scalar or flow collection, or
content the reader could not place. Other files are still checked, and the exit is the largest of
the per-file exits. A file that did not run is never reported as clean.

spec codes (VARDEFAULT is information and never changes the exit): UNTYPED NODEFAULT NODESC
UNKNOWNKEY BADTYPE REGEXSLASH REGEXANCHOR REGEXTYPE REGEXDEFAULT OPTDEFAULT RULESDEFAULT
HEADERCTX EMPTYINPUTS PARSE VARDEFAULT. REGEXDEFAULT uses Python re, which approximates RE2 for
anchored closed-set patterns; the CI Lint API is the proof.
Scope limits: spec reads only the first document of a file that has a top-level spec: header, and treats
only a file named .gitlab-ci.yml or .gitlab-ci.yaml as the pipeline root (NODEFAULT): an included file named
*.gitlab-ci.yml gets its inputs from its caller.
tags skips hidden jobs and global keys and prints a job that gets tags through extends: read it.
"""

from __future__ import annotations

import contextlib
import io
import json
import re
import sys
import tempfile
from pathlib import Path

BLOCK_HEADS = ("|", "|-", "|+", ">", ">-", ">+")
KEY = re.compile(r"""^("[^"]*"|'[^']*'|[^\s"'{\[#-].*?|-[^\s].*?):(\s|$)""")


class Unsupported(ValueError):
    """A construct the reader does not support; the file is reported as not read."""


class Raw(str):
    """A scalar's text. quoted is True for quoted and block scalars, which a loader never retypes."""

    quoted = False

    def __new__(cls, text, quoted=False):
        obj = super().__new__(cls, text)
        obj.quoted = quoted
        return obj


class Ref:
    """A !reference tag, kept opaque."""

    def __init__(self, text):
        self.text = text


class Alias:
    """A *name alias; resolved through ANCHORS only where a check needs the value."""

    def __init__(self, name):
        self.name = name


ANCHORS = {}


class Map(dict):
    """A mapping that remembers the 1-based line of each key."""

    def __init__(self):
        super().__init__()
        self.lines = {}


def merge_get(body, key, seen=()):
    """body[key], else the value a `<<: *anchor` merge brings in, else None. Aliases resolve one hop."""
    if not isinstance(body, Map):
        return None
    if key in body:
        val = body[key]
        return ANCHORS.get(val.name) if isinstance(val, Alias) else val
    sources = body.get("<<")
    for a in sources if isinstance(sources, list) else [sources]:
        if isinstance(a, Alias) and a.name in ANCHORS and a.name not in seen:
            found = merge_get(ANCHORS[a.name], key, (*seen, a.name))
            if found is not None:
                return found
    return None


def strip_comment(line):
    quote = None
    skip = False
    for k, c in enumerate(line):
        if skip:
            skip = False
        elif quote:
            if c == "\\" and quote == '"':
                skip = True
            elif c == quote:
                quote = None
        elif c in "\"'":
            quote = c
        elif c == "#" and (k == 0 or line[k - 1] in " \t"):
            return line[:k].rstrip()
    return line.rstrip()


def split_top(text, sep):
    parts, depth, quote, cur = [], 0, None, ""
    for c in text:
        if quote:
            quote = None if c == quote else quote
        elif c in "\"'":
            quote = c
        elif c in "{[":
            depth += 1
        elif c in "}]":
            depth -= 1
        elif c == sep and depth == 0:
            parts.append(cur)
            cur = ""
            continue
        cur += c
    return [*parts, cur]


def split_key(text):
    m = KEY.match(text)
    if not m:
        return None
    return unquote(m.group(1)), text[m.end(1) + 1 :].strip()


def unquote(text):
    text = text.strip()
    if text.startswith('"') and text.endswith('"') and len(text) > 1:
        try:
            return json.loads(text)
        except ValueError:
            return text[1:-1]
    if text.startswith("'") and text.endswith("'") and len(text) > 1:
        return text[1:-1].replace("''", "'")
    return text


def scalar(text):
    """A scalar, flow map, flow list or !reference tag; a quoted scalar keeps quoted=True."""
    text = text.strip()
    head = text[:1]
    if head in "\"'":
        if len(text) < 2 or text[-1] != head:
            raise Unsupported("multi-line or unbalanced quoted scalar")
        return Raw(unquote(text), quoted=True)
    if head in "{[":
        if text[-1] != ("}" if head == "{" else "]"):
            raise Unsupported("multi-line flow collection")
        if head == "{":
            out = Map()
            for part in split_top(text[1:-1], ","):
                pair = split_key(part.strip()) if part.strip() else None
                if pair:
                    no_alias(pair[0], "flow map key")
                    out[pair[0]] = scalar(pair[1]) if pair[1] else None
            return out
        return [scalar(p) for p in split_top(text[1:-1], ",") if p.strip()]
    if text.startswith("!reference"):
        return Ref(text)
    if head == "*" and re.fullmatch(r"\*[\w.-]+", text):
        return Alias(text[1:])
    return Raw(text)


def no_alias(text, where):
    if text.startswith(("&", "*")) or text == "<<":
        raise Unsupported(f"anchor or alias at {where}")


QUOTED = {'"': re.compile(r'"(?:[^"\\]|\\.)*"'), "'": re.compile(r"'(?:[^']|'')*'")}


def flow_depth(text):
    """Open brackets left at the end of text, ignoring quoted parts."""
    depth, quote = 0, None
    for c in text:
        if quote:
            quote = None if c == quote else quote
        elif c in "\"'":
            quote = c
        elif c in "{[":
            depth += 1
        elif c in "}]":
            depth -= 1
    return depth


def is_dash(text):
    return text == "-" or text.startswith("- ")


class Reader:
    def __init__(self, text, first=1):
        self.raw = text.splitlines()
        self.first = first
        self.i = 0

    def where(self):
        return f"line {self.first + self.i}"

    def peek(self):
        while self.i < len(self.raw):
            line = strip_comment(self.raw[self.i])
            if line.strip():
                return len(line) - len(line.lstrip(" ")), line.strip()
            self.i += 1
        return None

    def more(self, val, ind):
        """The value with its continuation lines: a multi-line quoted or flow scalar, or a wrapped plain one."""
        head = val[:1]
        if head in QUOTED:
            while not QUOTED[head].match(val):
                if self.i >= len(self.raw):
                    raise Unsupported("unterminated quoted scalar")
                val += " " + self.raw[self.i].strip()
                self.i += 1
            return strip_comment(val)
        if head in "{[" or val.startswith("!reference"):
            while flow_depth(val) > 0:
                if self.i >= len(self.raw):
                    raise Unsupported("unterminated flow collection")
                val += " " + strip_comment(self.raw[self.i]).strip()
                self.i += 1
            return val
        while (nxt := self.peek()) and nxt[0] > ind:
            val += " " + nxt[1]
            self.i += 1
        return val

    def finish(self):
        if self.peek() is not None:
            raise Unsupported(f"unread content at {self.where()}")

    def block(self, indent):
        nxt = self.peek()
        if nxt is None or nxt[0] < indent:
            return None
        if nxt[1].startswith(("{", "[")):
            self.i += 1
            return scalar(self.more(nxt[1], indent))
        return self.seq(nxt[0]) if is_dash(nxt[1]) else self.mapping(nxt[0])

    def seq(self, ind):
        out = []
        while (nxt := self.peek()) and nxt[0] == ind and is_dash(nxt[1]):
            rest = nxt[1][1:].lstrip()
            width = len(nxt[1]) - len(rest)
            anchor = None
            if rest.startswith("&"):
                tok, _, tail = rest.partition(" ")
                anchor, rest = tok[1:], tail.strip()
                width = len(nxt[1]) - len(rest)
            if not rest:
                self.i += 1
                out.append(self.block(ind + 1))
            elif rest in BLOCK_HEADS:
                self.i += 1
                out.append(self.scalar_block(ind, rest))
            elif split_key(rest):
                self.raw[self.i] = " " * (ind + width) + rest
                out.append(self.mapping(ind + width))
            else:
                self.i += 1
                out.append(scalar(self.more(rest, ind)))
            if anchor:
                ANCHORS[anchor] = out[-1]
        return out

    def mapping(self, ind):
        out = Map()
        while (nxt := self.peek()) and nxt[0] == ind and not is_dash(nxt[1]):
            pair = split_key(nxt[1])
            if pair is None:
                raise Unsupported(f"cannot read {nxt[1][:40]!r} at {self.where()}")
            key, val = pair
            lineno = self.first + self.i
            if key != "<<":
                no_alias(key, self.where())
            anchor = None
            if val.startswith("&"):
                tok, _, tail = val.partition(" ")
                anchor, val = tok[1:], tail.strip()
            self.i += 1
            out.lines[key] = lineno
            if val in BLOCK_HEADS:
                out[key] = self.scalar_block(ind, val)
            elif val:
                out[key] = scalar(self.more(val, ind))
            else:
                after = self.peek()
                same = after and after[0] == ind and is_dash(after[1])
                out[key] = self.seq(ind) if same else self.block(ind + 1)
            if anchor:
                ANCHORS[anchor] = out[key]
        return out

    def scalar_block(self, ind, head):
        body = []
        while self.i < len(self.raw):
            line = self.raw[self.i]
            if line.strip() and len(line) - len(line.lstrip(" ")) <= ind:
                break
            body.append(line)
            self.i += 1
        width = min((len(x) - len(x.lstrip(" ")) for x in body if x.strip()), default=0)
        lines = [x[width:] for x in body]
        return Raw(("\n" if head.startswith("|") else " ").join(lines).strip(), quoted=True)


def load(path, first_only=False):
    """The YAML documents of the file in order; an empty document is None. Raises Unsupported."""
    text = Path(path).read_text(encoding="utf-8").removeprefix("\ufeff")
    ANCHORS.clear()
    docs, cur, start = [], [], 1
    for n, line in enumerate([*text.splitlines(), "---"], 1):
        if strip_comment(line) in ("---", "..."):
            docs.append((cur, start))
            cur, start = [], n + 1
            if first_only and any(x.strip() for x in docs[-1][0]):
                break
        else:
            cur.append(line)
    out = []
    for lines, first in docs:
        if not any(strip_comment(x).strip() for x in lines):
            out.append(None)
            continue
        reader = Reader("\n".join(lines), first)
        out.append(reader.block(0))
        reader.finish()
    return out


# ---- YAML 1.1 scalar readings (the PyYAML and Psych resolver rules) ----

BOOL_T = {"yes", "Yes", "YES", "true", "True", "TRUE", "on", "On", "ON"}
BOOL_F = {"no", "No", "NO", "false", "False", "FALSE", "off", "Off", "OFF"}
NULLS = {"~", "null", "Null", "NULL"}
INT_BIN = re.compile(r"[-+]?0b[01_]+")
INT_OCT = re.compile(r"[-+]?0[0-7_]+")
INT_DEC = re.compile(r"[-+]?(?:0|[1-9][0-9_]*)")
INT_HEX = re.compile(r"[-+]?0x[0-9a-fA-F_]+")
INT_SEXA = re.compile(r"[-+]?[1-9][0-9_]*(?::[0-5]?[0-9])+")
FLOAT = re.compile(r"[-+]?[0-9][0-9_]*\.[0-9_]*(?:[eE][-+][0-9]+)?|\.[0-9_]+(?:[eE][-+][0-9]+)?")
FLOAT_SEXA = re.compile(r"[-+]?[0-9][0-9_]*(?::[0-5]?[0-9])+\.[0-9_]*")
FLOAT_SPECIAL = re.compile(r"[-+]?\.(?:inf|Inf|INF)|\.(?:nan|NaN|NAN)")
STAMP = re.compile(
    r"[0-9]{4}-[0-9]{2}-[0-9]{2}"
    r"|[0-9]{4}-[0-9]{1,2}-[0-9]{1,2}(?:[Tt]|[ \t]+)[0-9]{1,2}:[0-9]{2}:[0-9]{2}"
    r"(?:\.[0-9]*)?(?:[ \t]*(?:Z|[-+][0-9]{1,2}(?::[0-9]{2})?))?"
)


def sexagesimal(text):
    sign = -1 if text.startswith("-") else 1
    total = 0
    for part in text.lstrip("+-").replace("_", "").split(":"):
        total = total * 60 + float(part) if "." in part else total * 60 + int(part)
    return sign * total


def reading(text):
    """What a YAML 1.1 loader makes of an unquoted scalar, as JSON text; None when it stays text."""
    if text in BOOL_T:
        return "true"
    if text in BOOL_F:
        return "false"
    if text in NULLS:
        return "null"
    if INT_HEX.fullmatch(text):
        return json.dumps(int(text.replace("_", ""), 16))
    if INT_BIN.fullmatch(text):
        return json.dumps(int(text.replace("_", ""), 2))
    if INT_OCT.fullmatch(text):
        return json.dumps(int(text.replace("_", ""), 8))
    if INT_DEC.fullmatch(text):
        return json.dumps(int(text.replace("_", "")))
    if INT_SEXA.fullmatch(text):
        return json.dumps(int(sexagesimal(text)))
    if FLOAT_SEXA.fullmatch(text):
        return json.dumps(float(sexagesimal(text)))
    if FLOAT.fullmatch(text):
        return json.dumps(float(text.replace("_", "")))
    if FLOAT_SPECIAL.fullmatch(text):
        return json.dumps(float(text.lower().replace(".", "")))
    if STAMP.fullmatch(text):
        return "a timestamp"
    return None


def is_text(value):
    """True when a loader reads the value as a string, so a typed field accepts it."""
    if isinstance(value, Ref):
        return True
    return isinstance(value, Raw) and (value.quoted or reading(value) is None)


def is_false(value):
    return isinstance(value, Raw) and not value.quoted and value in BOOL_F


# ---- subcommands: each returns (message, counts_as_finding) lines ----

SHOULD_CODES = {"NODESC"}  # GL-INPUT-03 is SHOULD: printed, but the exit stays 0
INPUT_KEYS = {"type", "default", "description", "options", "regex", "rules"}
CTX = re.compile(r"\$\[\[ *component\.")
VAR = re.compile(r"\$\{?[A-Za-z_]")
RULES = re.compile(r"^[ -]*rules: *\$\[\[ *inputs\.([A-Za-z0-9_-]+) *\]\]", re.MULTILINE)
HEADER = re.compile(r"^spec:", re.MULTILINE)
JOB_SCOPE_SCRIPTS = ("script", "before_script", "after_script")
NOT_JOBS = {
    "default", "include", "stages", "variables", "workflow", "spec", "image",
    "services", "cache", "before_script", "after_script",
}  # fmt: skip
SEMVER_CASES = [
    ("1.0.0", True), ("1.0.1-rc.1", True), ("1.0.0+build.1", False), ("1.0", False),
    ("01.0.0", False), ("nightly1", False), ("2026-12-11", False),
]  # fmt: skip


def walk(x):
    if isinstance(x, dict):
        for v in x.values():
            yield from walk(v)
    elif isinstance(x, list):
        for v in x:
            yield from walk(v)
    else:
        yield x


def check_spec(path, name):
    text = Path(path).read_text(encoding="utf-8")
    if not HEADER.search(text):
        return []
    head = (load(path, first_only=True) or [None])[0]
    if not isinstance(head, Map) or "spec" not in head:
        return []
    spec = head["spec"]
    out = []
    if spec is not None and not isinstance(spec, Map):
        return [(f"{name}:{head.lines['spec']}: PARSE spec: is not a mapping", True)]
    spec = spec or Map()
    inputs = spec.get("inputs")
    if "inputs" in spec and inputs is None:
        out.append((f"{name}:{spec.lines['inputs']}: EMPTYINPUTS", True))
    if inputs is not None and not isinstance(inputs, Map):
        return [*out, (f"{name}:{spec.lines['inputs']}: PARSE spec:inputs is not a mapping", True)]
    # Only the root file can hold pipeline-level inputs, which nothing but a manual run supplies; an included
    # `ci-image.gitlab-ci.yml` or `.gitlab/ci/*.gitlab-ci.yml` gets its inputs from the `include: inputs:` of its caller.
    pipeline = Path(path).name in (".gitlab-ci.yml", ".gitlab-ci.yaml")
    rules_inputs = set(RULES.findall(text))
    for k, v in (inputs or {}).items():
        line = inputs.lines[k]
        body = v if isinstance(v, Map) else Map()
        d = body.get("default")
        kind = body.get("type", Raw("string"))
        found = []
        if "default" in body and not is_text(d) and "type" not in body:
            found.append("UNTYPED")
        if "default" not in body and "rules" not in body and pipeline:
            found.append("NODEFAULT")
        if "description" not in body:
            found.append("NODESC")
        if set(body) - INPUT_KEYS:
            found.append("UNKNOWNKEY")
        if kind not in ("string", "number", "boolean", "array"):
            found.append("BADTYPE")
        if "regex" in body:
            r = str(body["regex"])
            if r.startswith("/"):
                found.append("REGEXSLASH")
            if not (r.startswith("^") and r.endswith("$")):
                found.append("REGEXANCHOR")
            if kind != "string":
                found.append("REGEXTYPE")
            if isinstance(d, Raw) and _no_match(r, d):
                found.append("REGEXDEFAULT")
        options = body.get("options")
        if isinstance(options, list) and "default" in body and d not in options:
            found.append("OPTDEFAULT")
        if k in rules_inputs and not (isinstance(d, list) and d):
            found.append("RULESDEFAULT")
        strs = list(walk(body))
        if any(isinstance(s, Ref) or (isinstance(s, str) and CTX.search(s)) for s in strs):
            found.append("HEADERCTX")
        out += [(f"{name}:{line}: {code} {k}", code not in SHOULD_CODES) for code in found]
        if any(isinstance(s, str) and VAR.search(s) for s in strs):
            out.append(
                (f"{name}:{line}: VARDEFAULT {k} (literal text, review the use site)", False)
            )
    return out


def _no_match(pattern, text):
    try:
        return re.search(pattern, text) is None
    except re.error:
        return False  # not a Python pattern; the CI Lint API is the proof


def scopes(doc):
    """The top-level mapping and each job mapping of one document, with the owning key."""
    if isinstance(doc, Map):
        yield "", doc
        for key, val in doc.items():
            if isinstance(val, Map):
                yield key, val


def check_vars(path, name):
    out = []
    for doc in load(path):
        for _, scope in scopes(doc):
            block = scope.get("variables")
            for var, val in block.items() if isinstance(block, Map) else []:
                value = val.get("value") if isinstance(val, Map) else val
                if isinstance(value, Raw) and not value.quoted and value != "":
                    read = reading(value)
                    if read is not None and read != value:
                        line = block.lines[var]
                        out.append((f"{name}:{line}: {var}: {value} is read as {read}", True))
            for key in JOB_SCOPE_SCRIPTS:
                items = scope.get(key)
                for item in items if isinstance(items, list) else []:
                    if isinstance(item, Map):
                        line = min(item.lines.values())
                        out.append((f"{name}:{line}: {key} item is a mapping, quote it", True))
    return out


MERGED_VALUE = re.compile(r"|true|false|null|~|[-+]?[0-9][0-9_.:xXa-fA-FeE+-]*")
MERGED_VAR = re.compile(r"^  ([\w.-]+):(?: (.*))?$")


def check_merged(path, name):
    try:
        merged = json.loads(Path(path).read_text(encoding="utf-8")).get("merged_yaml")
    except (AttributeError, json.JSONDecodeError) as e:
        raise Unsupported(f"not CI Lint JSON ({e})") from e
    if not isinstance(merged, str):
        raise Unsupported("no merged_yaml in the response")
    out, in_vars = [], False
    for n, line in enumerate(merged.splitlines(), 1):
        if re.match(r"^\S", line):
            in_vars = line.startswith("variables:")
            continue
        m = MERGED_VAR.match(line) if in_vars else None
        if m and MERGED_VALUE.fullmatch(m.group(2) or ""):
            value = m.group(2) or "(empty)"
            out.append(
                (f"{name}: merged_yaml line {n}: {m.group(1)}: {value} is unquoted, coerced", True)
            )
    return out


def check_trig(path, name):
    out = []
    for doc in load(path):
        if not isinstance(doc, Map):
            continue
        for job, body in doc.items():
            if not isinstance(body, Map):
                continue
            trig = merge_get(body, "trigger")
            multi = isinstance(trig, Raw) or (isinstance(trig, Map) and "project" in trig)
            inherit = merge_get(body, "inherit")
            held = inherit.get("variables") if isinstance(inherit, Map) else None
            if multi and not is_false(held):
                msg = f"{job}: multi-project trigger without inherit: variables: false"
                out.append((f"{name}:{doc.lines[job]}: {msg}", True))
    return out


DEFAULT_TAGS = False  # set by run(): some listed file has a default: with tags


def tags_of(doc, name, seen=()):
    """True or False for the tags a job holds through << and extends in this file, None when an extends target is elsewhere."""
    body = doc.get(name)
    if merge_get(body, "tags"):
        return True
    ext = merge_get(body, "extends")
    unknown = False
    for raw in ext if isinstance(ext, list) else [ext] if ext is not None else []:
        target = str(raw)
        if target not in doc:
            unknown = True
        elif target not in seen:
            found = tags_of(doc, target, (*seen, name))
            if found:
                return True
            unknown = unknown or found is None
    return None if unknown else False


def check_tags(path, name):
    out = []
    for doc in load(path):
        if not isinstance(doc, Map):
            continue
        default = doc.get("default")
        if DEFAULT_TAGS or (isinstance(default, Map) and default.get("tags")):
            continue
        for job, body in doc.items():
            if job in NOT_JOBS or str(job).startswith(".") or not isinstance(body, Map):
                continue
            if tags_of(doc, job) is False:
                out.append(
                    (f"{name}:{doc.lines[job]}: {job}: no tags: and default: has none", True)
                )
    return out


def semver_pattern(doc):
    """The (line, value) of SEMVER_TAG in the top-level variables: of one document, or None."""
    block = doc.get("variables") if isinstance(doc, Map) else None
    if isinstance(block, Map) and "SEMVER_TAG" in block:
        return block.lines["SEMVER_TAG"], block["SEMVER_TAG"]
    return None


def check_semver(path, name):
    out = []
    for doc in load(path):
        found = semver_pattern(doc)
        if found is None:
            continue
        line, raw = found
        if not (
            isinstance(raw, Raw) and len(raw) > 2 and raw.startswith("/") and raw.endswith("/")
        ):
            out.append((f"{name}:{line}: SEMVER_TAG must be written '/^...$/'", True))
            continue
        try:
            pattern = re.compile(raw[1:-1])
        except re.error as e:
            raise Unsupported(f"SEMVER_TAG is not a Python pattern ({e})") from e
        wrong = [t for t, ok in SEMVER_CASES if bool(pattern.fullmatch(t)) != ok]
        if wrong:
            out.append((f"{name}:{line}: SEMVER_TAG verdicts wrong for {wrong}", True))
    return out


SUBS = {
    "spec": check_spec,
    "vars": check_vars,
    "trig": check_trig,
    "tags": check_tags,
    "semver": check_semver,
}


FUNCTION_FILES = {"func.yml", "step.yml"}


def has_default_tags(path):
    try:
        return any(
            isinstance(d, Map) and isinstance(d.get("default"), Map) and d["default"].get("tags")
            for d in load(path)
        )
    except (Unsupported, OSError, ValueError):
        return False


def run(sub, files, merged=False, display=None):
    """Lint the files, print findings, and return the exit code."""
    global DEFAULT_TAGS  # noqa: PLW0603
    check = check_merged if merged else SUBS[sub]
    worst, seen = 0, False
    if sub == "tags":
        DEFAULT_TAGS = any(has_default_tags(f) for f in files)
    for f in files:
        name = display(f) if display else f
        if not merged and Path(f).name in FUNCTION_FILES:
            continue  # a function spec has its own schema (GL-FUNC-07); func_yml.sh checks it
        try:
            lines = check(f, name)
        except (Unsupported, OSError, ValueError) as e:
            print(f"did not run: {name}: {e}")
            worst = max(worst, 2)
            continue
        if sub == "semver":
            seen = seen or any(semver_pattern(d) for d in load(f))
        for msg, _ in lines:
            print(msg)
        if any(counts for _, counts in lines):
            worst = max(worst, 1)
    if sub == "semver" and not merged and not seen and worst == 0:
        print(
            "gl_lint: no SEMVER_TAG variable in any file (read the release rule: an inline =~ test, or no tag gate at all, GL-CAT-06)"
        )
        worst = 1
    return worst


# ---- self-test ----


def expect(cond, msg):
    if not cond:
        raise SystemExit(f"self-test failed: {msg}")


def captured(*args, **kwargs):
    buf = io.StringIO()
    with contextlib.redirect_stdout(buf):
        status = run(*args, **kwargs)
    return status, buf.getvalue()


def NODESC_EXIT_OK():
    with tempfile.TemporaryDirectory() as tmp:
        f = Path(tmp) / "t.yml"
        f.write_text("spec:\n  inputs:\n    a:\n      default: x\n---\nj:\n  script: [x]\n")
        status, out = captured("spec", [str(f)])
        return status == 0 and "NODESC a" in out


def self_test():
    sample = (
        "a:\n  - x: 1  # note\n    y: {k: 'v, w', z: \"q\"}\n  - 'plain'\n  - |\n    block\n"
        "b: |\n  one\n  two\nc: !reference [.x, y]\n"
    )
    reader = Reader(sample)
    doc = reader.block(0)
    reader.finish()
    expect(doc["a"][0]["x"] == "1" and not doc["a"][0]["x"].quoted, f"reader: {doc['a'][0]}")
    expect(doc["a"][0]["y"]["k"] == "v, w" and doc["a"][0]["y"]["z"].quoted, f"flow map: {doc}")
    expect(doc["a"][1] == "plain" and doc["a"][2] == "block", f"seq items: {doc['a']}")
    expect(doc["b"] == "one\ntwo" and isinstance(doc["c"], Ref), f"scalars: {doc}")
    expect(doc.lines["b"] == 7, f"line of b: {doc.lines}")
    wrapped = (
        "k:v: &a one\n  two\nl: 'x\n  y'\nm: [a,\n  b]\nn: *a\n<<: [*a]\n"
        "o: &blk\n  p: 1\nq:\n  <<: *blk\n  r: 2\n"
    )
    reader = Reader(wrapped)
    ANCHORS.clear()
    doc = reader.block(0)
    reader.finish()
    expect(
        doc["k:v"] == "one two" and doc["l"] == "x y" and doc["m"] == ["a", "b"], f"wrapped: {doc}"
    )
    expect(isinstance(doc["n"], Alias) and ANCHORS["a"] == "one two", f"alias: {doc}")
    expect(
        merge_get(doc["q"], "p") == "1" and merge_get(doc["q"], "r") == "2", f"merge: {doc['q']}"
    )
    expect(NODESC_EXIT_OK(), "NODESC must not change the exit")
    lossy = {
        "0755": "493", "1.10": "1.1", "yes": "true", "1:30:00": "5400", "1:30": "90",
        "0x1F": "31", "1_000": "1000", "~": "null", "2026-12-11": "a timestamp",
        "012345": "5349", "On": "true", "+5": "5", ".5": "0.5",
    }  # fmt: skip
    for text, want in lossy.items():
        expect(reading(text) == want, f"reading({text!r}) = {reading(text)!r}, want {want!r}")
    for text in ("0", "10", "-5", "0.5", "3.0", "true", "false", "v1.10", "latest", "08", "1e3"):
        expect(reading(text) in (None, text), f"reading({text!r}) must stay {text!r}")
    here = Path(__file__).resolve().parent / "fixtures" / "gl_lint"

    def shown(path):
        return f"fixtures/gl_lint/{Path(path).parent.name}/{Path(path).name}"

    def twins(sub, pattern_bad, pattern_good, merged=False):
        folder = here / ("vars" if merged else sub)
        bads = sorted(p for p in folder.glob(pattern_bad) if p.suffix != ".expected")
        goods = sorted(p for p in folder.glob(pattern_good) if p.suffix != ".expected")
        label = f"{sub}{' --merged' if merged else ''}"
        expect(bads and goods, f"{label}: fixtures missing in {folder}")
        status, out = captured(sub, [str(p) for p in bads], merged=merged, display=shown)
        stem = "bad.merged" if merged else "bad"
        want = (folder / f"{stem}.expected").read_text(encoding="utf-8")
        expect(status == 1, f"{label}: bad must exit 1, got {status}")
        expect(out == want, f"{label}: bad output differs\n--- got\n{out}--- want\n{want}")
        status, out = captured(sub, [str(p) for p in goods], merged=merged, display=shown)
        expect(status == 0 and out == "", f"{label}: good must be silent, exit {status}: {out!r}")

    twins("spec", "bad*.yml", "good*.yml")
    with tempfile.TemporaryDirectory() as tmp:
        for kind in ("bad", "good"):
            root = Path(tmp) / kind
            root.mkdir()
            (root / ".gitlab-ci.yml").write_text(
                (here / "spec" / f"{kind}.root.txt").read_text(encoding="utf-8"), encoding="utf-8"
            )
            status, out = captured("spec", [str(root / ".gitlab-ci.yml")])
            want = (
                (1, f"{root / '.gitlab-ci.yml'}:4: NODEFAULT environment\n")
                if kind == "bad"
                else (0, "")
            )
            expect((status, out) == want, f"spec root {kind}: {status} {out!r}")
    twins("vars", "bad*.yml", "good.yml")
    twins("vars", "bad.merged.json", "good.merged.json", merged=True)
    twins("trig", "bad*.yml", "good*.yml")
    twins("tags", "bad*.yml", "good*.yml")
    twins("semver", "bad*.yml", "good*.yml")
    unreadable = here / "unsupported"
    for sub in ("spec", "vars", "trig", "tags", "semver"):
        fixture = ("spec-" if sub == "spec" else "") + "complex-key.yml"
        status, out = captured(sub, [str(unreadable / fixture)], display=shown)
        expect(
            status == 2 and out.startswith("did not run: ") and fixture in out,
            f"{sub} {fixture}: must exit 2 with did not run, got {status}: {out!r}",
        )
    mixed = [str(unreadable / "complex-key.yml"), str(here / "tags" / "bad.yml")]
    status, out = captured("tags", mixed, display=shown)
    expect(status == 2 and "no tags:" in out, f"mixed files: exit {status}: {out!r}")
    with tempfile.TemporaryDirectory() as tmp:
        merged = Path(tmp) / "x.json"
        merged.write_text('{"valid": false}', encoding="utf-8")
        status, out = captured("vars", [str(merged)], merged=True)
        expect(status == 2 and "no merged_yaml" in out, f"no merged_yaml: {status} {out!r}")
    status, out = captured("spec", [str(here / "missing.yml")])
    expect(status == 2 and "did not run" in out, f"missing file must exit 2: {status} {out!r}")
    print("gl_lint self-test ok")
    return 0


def main(argv):
    if argv == ["--self-test"]:
        return self_test()
    if not argv or argv[0] in ("-h", "--help"):
        print(__doc__)
        return 0 if argv else 2
    sub, rest = argv[0], argv[1:]
    merged = sub == "vars" and rest[:1] == ["--merged"]
    files = rest[1:] if merged else rest
    if sub not in SUBS or not files or any(f.startswith("-") for f in files):
        print(
            f"gl_lint: usage: gl_lint.py {{{','.join(SUBS)}}} FILE... (see --help)", file=sys.stderr
        )
        return 2
    return run(sub, files, merged=merged)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
