#!/usr/bin/env python3
"""Check that every WeaverOS phone feature reaches every surface.

The list is os/tools/capabilities.json. This checks, against the sources:

- every wasm host import named dev_* / http_* (os/linux/tui/src/devapi/**,
  wasm.rs) belongs to exactly one feature, and every import a feature
  names exists;
- every import is declared and called in the SDK (os/linux/wapps/weaver-phone);
- every SDK function a feature names exists (module::fn);
- every feature's permission exists (devapi/perms.rs);
- every feature with SDK functions is described in
  os/tools/phone-agent/PROMPT.md (its `prompt` words, and each SDK module
  as `module::`);
- every MCP tool a feature names exists in os/tools/devlink-mcp/devlink_mcp.py,
  every tool there belongs to a feature, and a feature without tools says
  why (`mcp_why`);
- every devlink service route a feature names is served (devsvc.rs);
- the feature table in docs/phone-agent.md is up to date
  (`--write` regenerates it).

Run: python3 os/tools/check_capabilities.py [--write]. `cargo test` in
os/linux/tui runs it (devsvc::tests::capabilities_consistent). Exit 1 and a
list of what is missing when something is.
"""

import importlib.util
import json
import os
import re
import sys

sys.dont_write_bytecode = True  # importing devlink_mcp.py must not leave __pycache__ in the tree

ROOT = os.path.normpath(os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", ".."))
CAPS = os.path.join(ROOT, "os/tools/capabilities.json")
HOST = os.path.join(ROOT, "os/linux/tui/src")
SDK = os.path.join(ROOT, "os/linux/wapps/weaver-phone/src")
PROMPT = os.path.join(ROOT, "os/tools/phone-agent/PROMPT.md")
MCP = os.path.join(ROOT, "os/tools/devlink-mcp/devlink_mcp.py")
DOC = os.path.join(ROOT, "docs/phone-agent.md")
BEGIN, END = "<!-- capabilities:begin (os/tools/check_capabilities.py --write) -->", "<!-- capabilities:end -->"


def read(p):
    with open(p, encoding="utf-8") as f:
        return f.read()


def rs_files(d):
    for base, _, files in os.walk(d):
        for f in sorted(files):
            if f.endswith(".rs"):
                yield os.path.join(base, f)


def host_imports():
    """dev_*/http_* names the wasm host links (module "loom")."""
    pat = re.compile(r'(?:def!\(\s*|func_wrap\(\s*"loom"\s*,\s*)"((?:dev|http)_[a-z0-9_]+)"')
    out = {}
    files = list(rs_files(os.path.join(HOST, "devapi"))) + [os.path.join(HOST, "wasm.rs")]
    for p in files:
        for m in pat.finditer(read(p)):
            out.setdefault(m.group(1), os.path.relpath(p, ROOT))
    return out


def strip_comments(src):
    return re.sub(r"//[^\n]*", "", src)


def sdk_functions():
    """{'module::fn' or 'fn'} of pub fns in weaver-phone, and all its source."""
    fns = set()
    text = ""
    for p in rs_files(SDK):
        src = strip_comments(read(p))
        text += src
        stem = os.path.splitext(os.path.basename(p))[0]
        top = [] if stem in ("lib", "mod") else [stem]
        stack = []  # (module name, depth at which it opened)
        depth = 0
        for line in src.splitlines():
            m = re.match(r"\s*pub\s+mod\s+([a-z_0-9]+)\s*\{", line)
            if m:
                stack.append((m.group(1), depth))
            f = re.match(r"\s*pub\s+(?:const\s+|unsafe\s+)?fn\s+([a-z_0-9]+)", line)
            if f:
                path = top + [s[0] for s in stack] + [f.group(1)]
                fns.add("::".join(path))
            depth += line.count("{") - line.count("}")
            while stack and depth <= stack[-1][1]:
                stack.pop()
    return fns, text


def perms():
    src = read(os.path.join(HOST, "devapi/perms.rs"))
    m = re.search(r"pub const ALL[^=]*=\s*\[(.*?)\];", src, re.S)
    return set(re.findall(r'\(\s*"([a-z_0-9]+)"', m.group(1) if m else ""))


def mcp_tools():
    spec = importlib.util.spec_from_file_location("devlink_mcp_checked", MCP)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return [t[0] for t in mod.TOOLS]


def served_routes():
    src = read(os.path.join(HOST, "devsvc.rs"))
    return set(re.findall(r'"((?:GET|POST|PUT|DELETE) /[a-z0-9/_]*)"', src))


def table(features):
    rows = ["| Feature | App imports (`loom`) | SDK (`weaver_phone`) | Perm | devlink | MCP tools |", "| --- | --- | --- | --- | --- | --- |"]
    for f in features:
        imp = ", ".join(f"`{i}`" for i in f["imports"]) or "-"
        mods = []
        for s in f["sdk"]:
            m = s.split("::")[0] + "::*" if "::" in s else s
            if m not in mods:
                mods.append(m)
        sdk = ", ".join(f"`{m}`" for m in mods) or "-"
        routes = ", ".join(f"`{r}`" for r in f["devlink"] + f.get("devlink_native", [])) or "-"
        mcp = ", ".join(f"`{t}`" for t in f["mcp"]) or ("- (" + f["mcp_why"] + ")")
        rows.append(f"| {f['id']}: {f['what']} | {imp} | {sdk} | {f['perm'] or '-'} | {routes} | {mcp} |")
    return "\n".join(rows)


def main():
    write = "--write" in sys.argv
    caps = json.loads(read(CAPS))
    features = caps["features"]
    errs = []

    ids = [f["id"] for f in features]
    for i in set(ids):
        if ids.count(i) > 1:
            errs.append(f"capabilities.json: feature id '{i}' twice")
    for f in features:
        for k in ("id", "what", "imports", "sdk", "perm", "prompt", "devlink", "mcp", "mcp_why"):
            if k not in f:
                errs.append(f"capabilities.json: feature '{f.get('id')}' has no '{k}'")
    if errs:
        return report(errs)

    # 1. host imports <-> features
    host = host_imports()
    owner = {}
    for f in features:
        for i in f["imports"]:
            if i in owner:
                errs.append(f"import {i} is in two features: {owner[i]} and {f['id']}")
            owner[i] = f["id"]
            if i not in host:
                errs.append(f"feature {f['id']}: import {i} is not linked by the host (os/linux/tui/src/devapi)")
    for i, where in sorted(host.items()):
        if i not in owner:
            errs.append(f"host import {i} ({where}) is in no feature of os/tools/capabilities.json")

    # 2. SDK: imports declared and wrapped, functions exist
    fns, sdk_src = sdk_functions()
    for i in sorted(owner):
        if not re.search(r"\bfn\s+" + i + r"\s*\(", sdk_src):
            errs.append(f"SDK: import {i} is not declared in os/linux/wapps/weaver-phone (extern \"C\" block, module loom)")
        elif len(re.findall(r"\b" + i + r"\s*\(", sdk_src)) < 2:
            errs.append(f"SDK: import {i} is declared but no wrapper calls it")
    for f in features:
        for s in f["sdk"]:
            if s not in fns:
                errs.append(f"feature {f['id']}: SDK function {s} not found in os/linux/wapps/weaver-phone")

    # 3. permissions
    known = perms()
    for f in features:
        if f["perm"] is not None and f["perm"] not in known:
            errs.append(f"feature {f['id']}: permission '{f['perm']}' is not in devapi/perms.rs ALL")

    # 4. PROMPT.md
    prompt = read(PROMPT)
    for f in features:
        if (f["imports"] or f["sdk"]) and not f["prompt"]:
            errs.append(f"feature {f['id']}: apps can use it but it has no 'prompt' words (describe it in PROMPT.md)")
        for w in f["prompt"]:
            if w not in prompt:
                errs.append(f"feature {f['id']}: '{w}' is not in os/tools/phone-agent/PROMPT.md")
        for s in f["sdk"]:
            if "::" in s and s.split("::")[0] + "::" not in prompt:
                errs.append(f"feature {f['id']}: SDK module '{s.split('::')[0]}::' is not in PROMPT.md")
        if f["perm"] and f"`{f['perm']}`" not in prompt:
            errs.append(f"feature {f['id']}: permission `{f['perm']}` is not in PROMPT.md's table")

    # 5. MCP
    try:
        tools = mcp_tools()
    except Exception as e:  # noqa: BLE001 - report, do not crash
        tools = []
        errs.append(f"devlink_mcp.py does not load: {e}")
    named = set()
    for f in features:
        for t in f["mcp"]:
            named.add(t)
            if t not in tools:
                errs.append(f"feature {f['id']}: MCP tool {t} is not in devlink_mcp.py")
        if not f["mcp"] and not f["mcp_why"]:
            errs.append(f"feature {f['id']}: no MCP tool and no mcp_why (add a tool, or say why an agent has no use for it)")
    for t in tools:
        if t not in named:
            errs.append(f"MCP tool {t} belongs to no feature in capabilities.json")

    # 6. devlink routes
    routes = served_routes()
    for f in features:
        for r in f["devlink"]:
            if r not in routes:
                errs.append(f"feature {f['id']}: devlink route '{r}' is not served in os/linux/tui/src/devsvc.rs")

    # 7. the table in docs/phone-agent.md
    doc = read(DOC)
    want = BEGIN + "\n" + table(features) + "\n" + END
    m = re.search(re.escape(BEGIN) + r".*?" + re.escape(END), doc, re.S)
    if write:
        new = doc.replace(m.group(0), want) if m else doc
        if not m:
            errs.append(f"docs/phone-agent.md: no {BEGIN} ... {END} block to write into")
        elif new != doc:
            with open(DOC, "w", encoding="utf-8") as fh:
                fh.write(new)
            print("docs/phone-agent.md: table written")
    elif not m:
        errs.append("docs/phone-agent.md has no capabilities table block")
    elif m.group(0) != want:
        errs.append("docs/phone-agent.md: the capabilities table is out of date (run os/tools/check_capabilities.py --write)")

    return report(errs, len(features), len(owner), len(tools))


def report(errs, nf=0, ni=0, nt=0):
    if errs:
        print(f"capabilities: {len(errs)} problem(s)")
        for e in errs:
            print("  - " + e)
        return 1
    print(f"capabilities: ok ({nf} features, {ni} app imports, {nt} MCP tools; every surface agrees)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
