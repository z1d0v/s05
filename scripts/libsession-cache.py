#!/usr/bin/env python3
import hashlib, json, os, shlex, shutil, subprocess, sys

HEADER_EXT = {".h", ".hpp", ".hxx", ".hh", ".inc", ".ipp", ".inl", ".tcc", ".def"}

def sha256_file(path):
    digest = hashlib.sha256()
    with open(path, "rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()

def expand(template, scope):
    out = []
    i = 0
    while i < len(template):
        if template[i] != "$":
            out.append(template[i])
            i += 1
            continue
        if i + 1 < len(template) and template[i + 1] == "$":
            out.append("$")
            i += 2
            continue
        if i + 1 < len(template) and template[i + 1] == "{":
            end = template.find("}", i + 2)
            key = template[i + 2:end]
            out.append(scope.get(key, ""))
            i = end + 1
            continue
        end = i + 1
        while end < len(template) and (template[end].isalnum() or template[end] == "_"):
            end += 1
        out.append(scope.get(template[i + 1:end], ""))
        i = end
    return "".join(out)

def parse_builds(path):
    lines = open(path, encoding="utf-8", errors="replace").read().splitlines()
    builds = []
    i = 0
    while i < len(lines):
        line = lines[i]
        if not line.startswith("build "):
            i += 1
            continue
        body = line[len("build "):]
        left, _, right = body.partition(": ")
        outputs = left.split()
        right = right.split(" || ")[0].split(" | ")[0]
        tokens = right.split()
        variables = {}
        i += 1
        while i < len(lines) and lines[i].startswith("  ") and " = " in lines[i]:
            key, value = lines[i].strip().split(" = ", 1)
            variables[key] = value
            i += 1
        builds.append((outputs, tokens[0] if tokens else "", tokens[1:], variables))
    return builds

def parse_rules(path):
    rules = {}
    name = None
    for line in open(path, encoding="utf-8", errors="replace"):
        if line.startswith("rule "):
            name = line.split()[1]
            rules[name] = {}
            continue
        if name and line.startswith("  ") and " = " in line:
            key, value = line.strip().split(" = ", 1)
            rules[name][key] = value
    return rules

def resolve(token, build):
    if not token or token.startswith("-") or token.startswith("@"):
        return None
    if os.path.isabs(token) and os.path.exists(token):
        return os.path.realpath(token)
    candidate = os.path.join(build, token)
    if os.path.exists(candidate):
        return os.path.realpath(candidate)
    return None

def copy_headers(src, dest):
    for dirpath, dirnames, filenames in os.walk(src):
        dirnames[:] = [name for name in dirnames if name not in (".git", "CMakeFiles") and not name.startswith(".")]
        for name in filenames:
            ext = os.path.splitext(name)[1].lower()
            if ext not in HEADER_EXT:
                continue
            source = os.path.join(dirpath, name)
            target = os.path.join(dest, os.path.relpath(source, src))
            os.makedirs(os.path.dirname(target), exist_ok=True)
            shutil.copy2(source, target)

def pack(root, build, final, fingerprint, inputs_path, cmake_hash):
    ninja = os.path.join(build, "build.ninja")
    rules_path = os.path.join(build, "CMakeFiles", "rules.ninja")
    if not os.path.isfile(ninja) or not os.path.isfile(rules_path):
        sys.exit("libsession pack: no ninja files in " + build)
    builds = parse_builds(ninja)
    rules = parse_rules(rules_path)
    wanted = [
        ("s05-client", "CXX_COMPILER__s05-client_", "CXX_EXECUTABLE_LINKER__s05-client_", True),
        ("envelope-check", "CXX_COMPILER__envelope-check_", "CXX_EXECUTABLE_LINKER__envelope-check_", False),
        ("send-state-test", "CXX_COMPILER__send-state-test_", "CXX_EXECUTABLE_LINKER__send-state-test_", False),
        ("quic-pause-test", "CXX_COMPILER__quic-pause-test_", "CXX_EXECUTABLE_LINKER__quic-pause-test_", False),
    ]
    commands = {}
    tmp = final + ".tmp-" + str(os.getpid())
    shutil.rmtree(tmp, ignore_errors=True)
    os.makedirs(tmp)
    copied = {}

    def ours(path):
        real = os.path.realpath(path)
        for base in (root, build):
            base = os.path.realpath(base)
            if real == base or real.startswith(base + os.sep):
                return True
        return False

    # Another checkout's headers are not this build. Leaving the path in the
    # saved command compiles against that tree on the next machine.
    def foreign_native(path):
        text = path.replace("\\", "/")
        if "/s05/native" not in text and "/s05/native" not in text:
            return False
        return not ours(path)

    def stash_include(token):
        path = resolve(token, build) or (token if os.path.isabs(token) else os.path.join(build, token))
        if not os.path.exists(path):
            sys.exit("libsession pack: missing include " + token)
        if not ours(path):
            return os.path.realpath(path) if os.path.isabs(path) else path
        real = os.path.realpath(path)
        if real in copied:
            return "@ART@/" + copied[real]
        rel = "files/inc/%d" % sum(1 for value in copied.values() if value.startswith("files/inc/"))
        if os.path.isdir(real):
            copy_headers(real, os.path.join(tmp, rel))
        else:
            os.makedirs(os.path.join(tmp, os.path.dirname(rel)), exist_ok=True)
            shutil.copy2(real, os.path.join(tmp, rel))
        copied[real] = rel
        return "@ART@/" + rel

    def stash_lib(token):
        path = resolve(token, build)
        if path is None:
            return token
        if path in copied:
            return "@ART@/" + copied[path]
        rel_src = os.path.relpath(path, os.path.realpath(build))
        if rel_src.startswith(".."):
            rel_src = os.path.basename(path)
        rel = "files/lib/" + rel_src
        os.makedirs(os.path.dirname(os.path.join(tmp, rel)), exist_ok=True)
        shutil.copy2(path, os.path.join(tmp, rel))
        copied[path] = rel
        return "@ART@/" + rel

    def rewrite(argv, kind):
        out = []
        i = 0
        while i < len(argv):
            arg = argv[i]
            nxt = argv[i + 1] if i + 1 < len(argv) else ""
            if arg.startswith("-Wl,--dependency-file"):
                i += 1
                continue
            if arg == "-Wl,--dependency-file" and nxt:
                i += 2
                continue
            if arg in ("-I", "-isystem", "-idirafter", "-iframework", "-isysroot") and nxt:
                if foreign_native(nxt):
                    i += 2
                    continue
                out.extend([arg, stash_include(nxt)])
                i += 2
                continue
            if arg.startswith("-I") and arg != "-I":
                if foreign_native(arg[2:]):
                    i += 1
                    continue
                out.append("-I" + stash_include(arg[2:]))
                i += 1
                continue
            if arg == "-o" and nxt:
                out.extend([arg, "@OBJECT@" if kind == "compile" else "@OUTPUT@"])
                i += 2
                continue
            if arg in ("-MF", "-MT") and nxt:
                i += 2
                continue
            if arg == "-MD":
                i += 1
                continue
            if kind == "compile" and arg.endswith(".cpp"):
                out.append("@SOURCE@"); i += 1; continue
            if kind == "link" and arg.endswith(".o"):
                if "@OBJECT@" not in out: out.append("@OBJECT@")
                i += 1; continue
            if arg.endswith(".a") or (resolve(arg, build) or "").endswith(".a"):
                out.append(stash_lib(arg))
                i += 1
                continue
            out.append(arg)
            i += 1
        return out

    def command_for(rule_name, output, inputs, variables, kind):
        rule = rules.get(rule_name)
        if not rule or "command" not in rule:
            sys.exit("libsession pack: missing rule " + rule_name)
        scope = dict(variables)
        scope.update({"in": " ".join(inputs), "out": output, "TARGET_FILE": output,
                      "LAUNCHER": "", "CODE_CHECK": "", "PRE_LINK": ":", "POST_BUILD": ":"})
        text = expand(rule["command"], scope)
        # Drop the ninja "true &&" wrappers around the compiler.
        compiler = ""
        for part in (piece.strip() for piece in text.split("&&")):
            head = part.split()[:1]
            if not head:
                continue
            base = os.path.basename(head[0])
            if base in ("g++", "c++", "clang++") or head[0] in ("g++", "c++", "clang++"):
                compiler = part
                break
        if not compiler:
            sys.exit("libsession pack: no compiler command in " + rule_name)
        argv = shlex.split(compiler)
        if argv and os.path.basename(argv[0]) == "ccache":
            argv = argv[1:]
        return rewrite(argv, kind)

    for name, compile_token, link_token, required in wanted:
        compiled = [item for item in builds if compile_token in item[1] and any(token.endswith(".cpp") for token in item[2])]
        linked = [item for item in builds if item[1].startswith(link_token)]
        if not compiled or not linked:
            if required:
                sys.exit("libsession pack: " + name + " is not in the ninja file")
            continue
        outputs, rule, inputs, variables = compiled[0]
        compile_argv = command_for(rule, outputs[0], inputs, variables, "compile")
        outputs, rule, inputs, variables = linked[0]
        link_argv = command_for(rule, outputs[0], inputs, variables, "link")
        commands[name] = {"compile": compile_argv, "link": link_argv}
    if "s05-client" not in commands:
        sys.exit("libsession pack: s05-client commands were not captured")
    with open(os.path.join(tmp, "commands.json"), "w", encoding="utf-8") as handle:
        json.dump(commands, handle, indent=2)
        handle.write("\n")
    manifest = []
    for dirpath, dirnames, filenames in os.walk(os.path.join(tmp, "files")):
        dirnames.sort()
        for name in sorted(filenames):
            path = os.path.join(dirpath, name)
            rel = os.path.relpath(path, tmp)
            manifest.append(sha256_file(path) + "  " + rel)
    manifest.append(sha256_file(os.path.join(tmp, "commands.json")) + "  commands.json")
    manifest.sort()
    with open(os.path.join(tmp, "manifest.sha256"), "w", encoding="utf-8") as handle:
        handle.write("\n".join(manifest) + "\n")
    with open(inputs_path, "rb") as handle:
        raw_inputs = handle.read()
    if hashlib.sha256(raw_inputs).hexdigest() != fingerprint:
        sys.exit("libsession pack: input hash does not match the fingerprint")
    inputs = raw_inputs.decode().splitlines()
    with open(os.path.join(tmp, "stamp"), "w", encoding="utf-8") as handle:
        handle.write("fingerprint %s\n" % fingerprint)
        handle.write("cmake %s\n" % cmake_hash)
        for line in inputs:
            handle.write("input %s\n" % line)
    os.makedirs(os.path.dirname(final), exist_ok=True)
    shutil.rmtree(final, ignore_errors=True)
    os.rename(tmp, final)
    print(final)

def check(entry, fingerprint):
    stamp = os.path.join(entry, "stamp")
    manifest_path = os.path.join(entry, "manifest.sha256")
    if not os.path.isfile(stamp) or not os.path.isfile(manifest_path):
        sys.exit(1)
    recorded = {}
    inputs = []
    for line in open(stamp, encoding="utf-8"):
        if line.startswith("fingerprint "):
            recorded["fingerprint"] = line.split(None, 1)[1].strip()
        elif line.startswith("input "):
            inputs.append(line[len("input "):].rstrip("\n"))
    digest = hashlib.sha256(("\n".join(inputs) + "\n").encode()).hexdigest()
    if recorded.get("fingerprint") != fingerprint or digest != fingerprint:
        sys.exit(1)
    archives = 0
    header = False
    for line in open(manifest_path, encoding="utf-8"):
        line = line.strip()
        if not line:
            continue
        expect, rel = line.split(None, 1)
        path = os.path.join(entry, rel)
        if not os.path.isfile(path) or sha256_file(path) != expect:
            sys.exit(1)
        if rel.endswith(".a"):
            archives += 1
            subprocess.check_call(["ar", "t", path], stdout=subprocess.DEVNULL)
        if rel.endswith("session/client.hpp"):
            header = True
    commands = json.load(open(os.path.join(entry, "commands.json"), encoding="utf-8"))
    if archives < 1 or not header or "compile" not in commands.get("s05-client", {}):
        sys.exit(1)

def compile_one(entry, name, source, output):
    commands = json.load(open(os.path.join(entry, "commands.json"), encoding="utf-8"))
    if name not in commands:
        sys.exit("libsession compile: no saved commands for " + name)
    os.makedirs(os.path.dirname(output), exist_ok=True)
    sources = [s for s in source.split(",") if s]
    repo = os.path.realpath(os.path.dirname(os.path.dirname(sources[0])))
    native, art = os.path.join(repo, "native"), os.path.realpath(entry)
    def sub(args, src="", objs=()):
        replaced = []
        for arg in args:
            if arg == "@OBJECT@":
                replaced.extend(objs); continue
            arg = arg.replace("@ART@", entry).replace("@SOURCE@", src).replace("@OUTPUT@", output)
            if arg.startswith("-Wl,--dependency-file"): continue
            path = arg[2:] if arg.startswith("-I") else arg
            if "/s05/native" in path.replace("\\", "/") or "/s05/native" in path.replace("\\", "/"):
                real = os.path.realpath(path) if os.path.isabs(path) and os.path.exists(path) else path
                if real != native and not real.startswith(native + os.sep) and real != art and not real.startswith(art + os.sep):
                    continue
            replaced.append(arg)
        return replaced
    objs = []
    for idx, src in enumerate(sources):
        obj = f"{output}.{idx}.o" if len(sources) > 1 else output + ".o"
        objs.append(obj)
        if subprocess.call(sub(commands[name]["compile"], src, [obj])) != 0:
            sys.exit("libsession compile: " + name + " compile failed")
    if subprocess.call(sub(commands[name]["link"], sources[0], objs)) != 0:
        sys.exit("libsession compile: " + name + " link failed")

def main():
    action = sys.argv[1]
    if action == "pack":
        pack(sys.argv[2], sys.argv[3], sys.argv[4], sys.argv[5], sys.argv[6], sys.argv[7])
    elif action == "check":
        check(sys.argv[2], sys.argv[3])
    elif action == "compile":
        compile_one(sys.argv[2], sys.argv[3], sys.argv[4], sys.argv[5])
    else:
        sys.exit("libsession: unknown helper " + action)

if __name__ == "__main__":
    main()
