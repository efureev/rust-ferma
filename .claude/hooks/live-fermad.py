#!/usr/bin/env python3
"""PreToolUse hook: keeps a shell command of the agent away from the fermad the owner works in.

`fermactl` takes its socket from FERMA_SOCKET, and in a tab of Ferma that is the owner's own
fermad; without the variable it takes the same path by default. So a forgotten variable is no
error: `fermactl shutdown` at the end of a check would end every tab.

Refused, unless the command itself names another socket:
- `fermactl shutdown | kill | upgrade`, and `send` and `attach`, which type into a tab: a line end runs a command;
- `ferma` and `fermad` outside /Applications (a debug build would join the owner's fermad).
Refused as well: `pkill`, `killall`, `kill $(pgrep ...)` whose pattern fits the owner's Ferma.

It reads the text of the command: a call inside a script file or behind `source` is not seen.
A guard against slips, not against intent. Tests: python3 .claude/hooks/test_live_fermad.py
"""

import json
import os
import re
import subprocess
import sys

DANGEROUS = {"shutdown", "kill", "upgrade", "send", "attach"}
SHELLS = {"sh", "bash", "zsh", "dash"}
KEYWORDS = {"if", "then", "else", "elif", "do", "while", "until", "!", "{", "time"}
PREFIXES = {"env", "command", "builtin", "exec", "nohup", "nice", "sudo", "caffeinate", "timeout", "taskpolicy", "arch"}
# Options of the prefixes above that take a value of their own.
PREFIX_VALUES = {"-u", "-n", "-c", "-k", "-s", "-t", "-w"}
OPERATORS = ("&&", "||", ";;", "|&", "&>>", "&>", ">>", "<<<", "<<-", "<<", ">&", "<&", ">|", ">", "<", ";", "|", "&", "(", ")", "\n")
REDIRECTS = {"&>>", "&>", ">>", "<<<", ">&", "<&", ">|", ">", "<"}


class Unclear(Exception):
    """The text does not read as a shell command."""


class Word:
    """A word of the command: its text as written without quotes, and what its $(...) run."""

    def __init__(self):
        self.text = ""
        self.inner = []


def closing(s, i):
    """The index after the `)` that closes the `$(` or `(` whose inside begins at i."""
    depth, quote = 1, ""
    while i < len(s):
        c = s[i]
        if quote:
            if c == "\\" and quote == '"':
                i += 1
            elif c == quote:
                quote = ""
        elif c in "'\"":
            quote = c
        elif c == "\\":
            i += 1
        elif c == "(":
            depth += 1
        elif c == ")":
            depth -= 1
            if depth == 0:
                return i + 1
        i += 1
    raise Unclear("$( without )")


def tokens(s):
    """Operators as strings, words as Word; the bodies of here-documents come after `<<`."""
    out, word, i, heredocs = [], None, 0, []

    def end():
        nonlocal word
        if word is not None:
            out.append(word)
        word = None

    def substitution(i):
        """A `$(...)` or backticks at i: into the word and its inner commands."""
        if s[i] == "`":
            j = s.find("`", i + 1)
            if j < 0:
                raise Unclear("one backtick")
            word.inner.append(s[i + 1 : j])
            j += 1
        else:
            j = closing(s, i + 2)
            if not s.startswith("$((", i):
                word.inner.append(s[i + 2 : j - 1])
        word.text += s[i:j]
        return j

    while i < len(s):
        c = s[i]
        if c == "\\" and i + 1 < len(s):
            if s[i + 1] != "\n":
                word = word or Word()
                word.text += s[i + 1]
            i += 2
        elif c == "'":
            j = s.find("'", i + 1)
            if j < 0:
                raise Unclear("one quote")
            word = word or Word()
            # A `$` in single quotes is no variable.
            word.text += s[i + 1 : j].replace("$", "\0")
            i = j + 1
        elif c == '"':
            word = word or Word()
            i += 1
            while i < len(s) and s[i] != '"':
                if s[i] == "\\" and i + 1 < len(s):
                    word.text += s[i + 1]
                    i += 2
                elif s[i] == "`" or s.startswith("$(", i):
                    i = substitution(i)
                else:
                    word.text += s[i]
                    i += 1
            if i >= len(s):
                raise Unclear("one double quote")
            i += 1
        elif c == "`" or s.startswith("$(", i):
            word = word or Word()
            i = substitution(i)
        elif c == "#" and word is None:
            j = s.find("\n", i)
            i = len(s) if j < 0 else j
        elif c in " \t":
            end()
            i += 1
        elif op := next((o for o in OPERATORS if s.startswith(o, i)), None):
            # `2>` and `3<&-`: the number belongs to the redirection.
            if op in REDIRECTS and word is not None and word.text.isdigit():
                word = None
            end()
            i += len(op)
            if op in ("<<", "<<-"):
                m = re.compile(r"[ \t]*(['\"]?)([^\s'\";|&()<>]+)\1").match(s, i)
                if not m:
                    raise Unclear("<< without a name")
                heredocs.append((m.group(2), op == "<<-", len(out)))
                out.append("<<")
                i = m.end()
            elif op == "\n" and heredocs:
                for name, tabs, at in heredocs:
                    body = []
                    while True:
                        if i >= len(s):
                            break
                        j = s.find("\n", i)
                        j = len(s) if j < 0 else j
                        line, i = s[i:j], j + 1
                        if (line.lstrip("\t") if tabs else line) == name:
                            break
                        body.append(line)
                    out[at] = ("<<", "\n".join(body))
                heredocs = []
                out.append("\n")
            else:
                out.append(op)
        else:
            word = word or Word()
            word.text += c
            i += 1
    end()
    return out


def expand(text, env):
    """Variables with the values known here; one that is not set is empty, as in the shell."""

    def value(m):
        name = m.group(1) or m.group(3)
        got = env.get(name, "")
        rest = m.group(2) or ""
        if not got and rest[:2] in (":-", ":="):
            return expand(rest[2:], env)
        return got

    text = re.sub(r"\$\{(\w+)((?::?[-=+?])[^}]*)?\}|\$(\w+)", value, text)
    return text.replace("\0", "$")


def same_place(a, b):
    return os.path.realpath(a) == os.path.realpath(b)


class Live:
    """The owner's Ferma: its sockets and its processes as (program, command line)."""

    def __init__(self, sockets, processes):
        self.sockets = sockets
        self.processes = processes

    @staticmethod
    def found():
        sockets = [s for s in [os.environ.get("FERMA_SOCKET")] if s]
        try:
            # Darwin's _CS_DARWIN_USER_TEMP_DIR, where Ferma keeps its socket by default.
            sockets.append(os.path.join(os.confstr(65537), "ferma", "fermad.sock"))
        except (OSError, TypeError, ValueError):
            pass
        processes = []
        ps = subprocess.run(["/bin/ps", "-Axww", "-o", "args="], capture_output=True, text=True, errors="replace", timeout=5)
        for args in ps.stdout.splitlines():
            program = args.split(" ", 1)[0]
            name = os.path.basename(program)
            mine = program.startswith("/Applications/") or any(f"--socket {s}" in args for s in sockets)
            if name in ("ferma", "fermad") and mine:
                processes.append((name, args))
        return Live(sockets, processes)

    def is_socket(self, path):
        return any(same_place(path, s) for s in self.sockets)

    def matched(self, pattern, whole_line, exact):
        """Whether pkill or killall with this pattern would reach the owner's Ferma."""
        for name, args in self.processes:
            text = args if whole_line else name
            try:
                hit = re.fullmatch(pattern, text) if exact else re.search(pattern, text)
            except re.error:
                hit = pattern in text
            if hit:
                return True
        return False


def names_own_socket(env, live):
    """Whether this command said itself which fermad it means, and it is not the owner's."""
    sock = env.get("FERMA_SOCKET", "")
    return env.get(" named") == "yes" and sock != "" and not live.is_socket(sock)


def assign(env, name, raw):
    env[name] = expand(raw, env)
    if name == "FERMA_SOCKET":
        env[" named"] = "yes"


NEED = "укажи свой сокет в самой команде: FERMA_SOCKET=<scratchpad>/run/fermad.sock {0}"


def pattern_hits(args, live, killall=False):
    """The words after pkill, pgrep or killall: whether they pick the owner's Ferma."""
    whole = exact = False
    patterns, skip = [], False
    for a in args:
        if skip:
            skip = False
        elif a.startswith("-") and len(a) > 1 and not a.startswith("--"):
            flags = a[1:]
            if flags.isdigit() or flags.isupper():
                continue  # a signal: -9, -TERM
            whole = whole or "f" in flags
            exact = exact or "x" in flags
            skip = flags[-1] in "PtuUGgsFJ"
        elif not a.startswith("--"):
            patterns.append(a)
    return any(live.matched(p, whole and not killall, exact or killall) for p in patterns)


def simple(words, env, live, piped_from_live):
    """One simple command. Gives the reason to refuse it, or None; changes env as it would."""
    words = list(words)
    for w in words:
        for inner in w.inner:
            if reason := check(inner, dict(env), live):
                return reason
    here = dict(env)
    assigned = []
    while words:
        t = words[0].text
        m = re.match(r"(\w+)=(.*)", t, re.S)
        if m:
            assigned.append((m.group(1), m.group(2)))
            assign(here, m.group(1), m.group(2))
            words.pop(0)
        elif t in KEYWORDS:
            words.pop(0)
        elif os.path.basename(t) in PREFIXES:
            words.pop(0)
            while words and words[0].text.startswith("-"):
                option = words.pop(0).text
                if option in PREFIX_VALUES and words:
                    if option == "-u" and words[0].text == "FERMA_SOCKET":
                        here.pop("FERMA_SOCKET", None)
                        here.pop(" named", None)
                    words.pop(0)
            if os.path.basename(t) == "timeout" and words:
                words.pop(0)
        else:
            break
    if not words:
        for name, raw in assigned:
            assign(env, name, raw)
        return None

    program = expand(words[0].text, here)
    name = os.path.basename(program)
    args = [expand(w.text, here) for w in words[1:]]

    if name in ("export", "typeset", "declare", "local"):
        for w in words[1:]:
            if m := re.match(r"(\w+)=(.*)", w.text, re.S):
                assign(env, m.group(1), m.group(2))
        return None
    if name == "unset":
        for a in args:
            env.pop(a, None)
            if a == "FERMA_SOCKET":
                env.pop(" named", None)
        return None
    if name in SHELLS and any(re.fullmatch(r"-[a-z]*c", a) for a in args):
        at = next(i for i, a in enumerate(args) if re.fullmatch(r"-[a-z]*c", a))
        return check(args[at + 1], here, live) if at + 1 < len(args) else None
    if name == "eval":
        return check(" ".join(args), env, live)
    if name == "cargo" and "run" in args and "--example" not in args:
        split = args.index("--") if "--" in args else len(args)
        own, rest = args[:split], args[split + 1 :]
        target = " ".join(own)
        if "fermactl" in target:
            name, program, args = "fermactl", "target/fermactl", rest
        elif re.search(r"\bferma-(app|daemon)\b|--bin[ =]fermad?\b", target):
            name, program, args = "ferma", "target/ferma", rest

    if name == "fermactl":
        command = next((a for a in args if not a.startswith("-")), "")
        if command in DANGEROUS and not names_own_socket(here, live):
            return f"fermactl {command} без своего сокета действует на fermad, в котором работает владелец: " + NEED.format(
                f"fermactl {command}"
            )
    elif name in ("ferma", "fermad") and not program.startswith("/Applications/"):
        sock = args[args.index("--socket") + 1] if "--socket" in args[:-1] else None
        named = bool(sock) and not live.is_socket(sock)
        if not named and not names_own_socket(here, live) and not {"--version", "--help", "--state-formats"} & set(args):
            return f"отладочная {name} без своего сокета подключится к fermad, в котором работает владелец: " + NEED.format(program)
    elif name in ("pkill", "killall"):
        if pattern_hits(args, live, killall=name == "killall"):
            return f"под шаблон {name} попадает Ferma, в которой работает владелец: останови свой процесс по номеру (kill <pid>)"
    elif name == "kill" or (name == "xargs" and "kill" in args):
        found = any(reaches(inner, here, live) for w in words for inner in w.inner)
        if found or (name == "xargs" and piped_from_live):
            return "pgrep находит Ferma, в которой работает владелец: останови свой процесс по его номеру"
    return None


def reaches(text, env, live):
    """Whether `text` lists the owner's Ferma with pgrep."""
    m = re.search(r"\bpgrep\s+([^|;&]*)", text)
    if not m:
        return False
    return pattern_hits([expand(w.text, env) for w in tokens(m.group(1)) if isinstance(w, Word)], live)


def check(text, env, live):
    """The reason to refuse the command `text`, or None."""
    scopes, words, piped = [], [], False
    skip = False  # the word after a redirection is a file
    heredoc = None

    def run():
        nonlocal words, heredoc, piped
        reason = simple(words, env, live, piped) if words else None
        if not reason and heredoc is not None and words:
            # A here-document is a script only when a shell reads it.
            if os.path.basename(words[0].text) in SHELLS:
                reason = check(heredoc, dict(env), live)
        piped = bool(words) and words[0].text.endswith("pgrep") and pattern_hits(
            [expand(w.text, env) for w in words[1:]], live
        )
        words, heredoc = [], None
        return reason

    for t in tokens(text):
        if isinstance(t, Word):
            if skip:
                skip = False
                for inner in t.inner:
                    if reason := check(inner, dict(env), live):
                        return reason
            else:
                words.append(t)
        elif isinstance(t, tuple):
            heredoc = t[1]
        elif t in REDIRECTS:
            skip = True
        else:
            if reason := run():
                return reason
            if t not in ("|", "|&"):
                piped = False
            if t == "(":
                scopes.append(dict(env))
            elif t == ")" and scopes:
                env.clear()
                env.update(scopes.pop())
    return run()


def decide(command, live=None, env=None):
    if not re.search(r"ferma", command):
        return None
    env = dict(os.environ if env is None else env)
    live = live or Live.found()
    try:
        return check(command, env, live)
    except (Unclear, RecursionError) as e:
        commands = "|".join(sorted(DANGEROUS))
        if re.search(rf"fermactl\W[^\n]*\b({commands})\b|\b(pkill|killall)\b[^\n]*ferma", command):
            return f"команду не удалось разобрать ({e}), а в ней есть действие над Ferma: запусти его отдельной простой командой"
        return None


def main():
    command = (json.load(sys.stdin).get("tool_input") or {}).get("command") or ""
    if reason := decide(command):
        out = {"hookEventName": "PreToolUse", "permissionDecision": "deny", "permissionDecisionReason": reason}
        print(json.dumps({"hookSpecificOutput": out}, ensure_ascii=False))


if __name__ == "__main__":
    main()
