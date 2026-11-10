"""Weave, the WeaverOS app language, in Python.

This is the second implementation of docs/34-weave-apps.md (the phone's is
os/shell/src/script). The app builder uses it to check that an app Claude
wrote compiles and survives a test run before it is offered for the phone.
Keep it in step with the Rust one: both test suites run apps/weave/*.wapp.

    python3 weave.py app.wapp      # check one app, print problems
"""

import math
import re
import sys
import time

MAX_SOURCE = 64 * 1024
MAX_NEST = 40
MAX_DEPTH = 24
MAX_LIST = 20_000
MAX_TEXT = 100_000
SETUP_STEPS = 2_000_000
CALL_STEPS = 400_000
INT_MAX = 2147483647
MAX_JSON = 200 * 1024
MAX_PIXELS = 3_000_000
CHECK_SECONDS = 10

PURE_FNS = {
    "len": (1, 1), "str": (1, 1), "num": (1, 1), "int": (1, 1), "floor": (1, 1), "ceil": (1, 1),
    "round": (1, 1), "abs": (1, 1), "min": (1, 255), "max": (1, 255), "sqrt": (1, 1), "pow": (2, 2),
    "sin": (1, 1), "cos": (1, 1), "atan2": (2, 2), "rand": (0, 2), "clamp": (3, 3), "push": (2, 2),
    "pop": (1, 1), "insert": (3, 3), "remove": (2, 2), "contains": (2, 2), "index_of": (2, 2),
    "slice": (2, 3), "keys": (1, 1), "values": (1, 1), "has": (2, 2), "del": (2, 2), "split": (1, 2),
    "join": (1, 2), "upper": (1, 1), "lower": (1, 1), "trim": (1, 1), "replace": (3, 3),
    "starts_with": (2, 2), "ends_with": (2, 2), "repeat": (2, 2), "pad_start": (2, 3),
    "pad_end": (2, 3), "fixed": (2, 2), "range": (1, 3), "sort": (1, 1), "reverse": (1, 1),
    "type": (1, 1), "code": (1, 1), "chr": (1, 1), "copy": (1, 1), "sign": (1, 1), "is_num": (1, 1),
    "tan": (1, 1), "log": (1, 1),
}
HOST_FNS = {
    "clear": (0, 1), "rect": (4, 5), "frame": (4, 5), "circle": (3, 4), "pixel": (2, 3), "line": (4, 5),
    "text": (3, 4), "label": (3, 4), "mono": (3, 4), "big": (3, 4), "ctext": (2, 3), "wrap": (4, 5),
    "text_width": (1, 1), "line_height": (0, 0), "title": (1, 1), "panel": (4, 5), "glow": (4, 6),
    "menu": (3, 3), "softkeys": (1, 3), "toast": (1, 1), "beep": (0, 1), "exit": (0, 0),
    "prompt": (2, 3), "time": (0, 0), "now": (0, 0), "save": (2, 2), "load": (1, 2),
}
DRAW_FNS = {"clear", "rect", "frame", "circle", "pixel", "line", "text", "label", "mono", "big",
            "ctext", "wrap", "title", "panel", "glow", "menu"}
COLOURS = ["accent", "hot", "deep", "ink", "dim", "bg", "surface", "raised", "stone", "ok", "danger",
           "agent", "decide", "cold", "ember", "paper", "black", "white"]
BEEPS = ["click", "spark", "ping", "orbit", "pixel", "chime"]
CONSTANTS = {"WIDTH": 240.0, "HEIGHT": 286.0, "PI": math.pi}
KEYS = ["up", "down", "left", "right", "ok", "menu", "back", "call", "*", "#"] + [str(i) for i in range(10)]
KEYWORDS = {"let", "var", "const", "fn", "function", "if", "else", "while", "for", "in", "return",
            "break", "continue", "true", "false", "nil"}
PUNCT = ["==", "!=", "<=", ">=", "&&", "||", "+=", "-=", "*=", "/=", "%=", "++", "--", "(", ")", "{",
         "}", "[", "]", ",", ";", ":", ".", "=", "<", ">", "+", "-", "*", "/", "%", "!", "?", "&"]


class WeaveError(Exception):
    def __init__(self, line, msg):
        super().__init__(f"line {line}: {msg}" if line else msg)
        self.line = line
        self.msg = msg


class Fail(Exception):
    """An error without a line yet (the interpreter adds it)."""


# ---------------------------------------------------------------- values
# nil None, bool, float, str, list (Python list), map (Map: insertion-ordered dict)

class Map(dict):
    pass


def type_name(v):
    if v is None:
        return "nil"
    if isinstance(v, bool):
        return "bool"
    if isinstance(v, float):
        return "number"
    if isinstance(v, str):
        return "text"
    if isinstance(v, list):
        return "list"
    return "map"


def truthy(v):
    if v is None:
        return False
    if isinstance(v, bool):
        return v
    if isinstance(v, float):
        return v != 0.0
    if isinstance(v, str):
        return v != ""
    return True


def fmt_num(n):
    if math.isnan(n):
        return "nan"
    if math.isinf(n):
        return "inf" if n > 0 else "-inf"
    if n == math.trunc(n) and abs(n) < 1e15:
        return str(int(n))
    s = "%.6f" % n
    s = s.rstrip("0").rstrip(".")
    return "0" if s == "-0" else s


def to_text(v):
    out = []
    _write_text(v, out, 0, [0])
    return "".join(out)


def _write_text(v, out, depth, used):
    # Stop at the text limit, like the phone (shared lists could print
    # exponentially much). `used` counts bytes written so far.
    if used[0] > MAX_TEXT:
        return

    def put(t):
        out.append(t)
        used[0] += len(t.encode("utf-8")) if not t.isascii() else len(t)

    if v is None:
        put("nil")
    elif isinstance(v, bool):
        put("true" if v else "false")
    elif isinstance(v, float):
        put(fmt_num(v))
    elif isinstance(v, str):
        put(v)
    elif isinstance(v, list):
        if depth > 8:
            put("[...]")
            return
        put("[")
        for i, x in enumerate(v):
            if i:
                put(", ")
            _write_text(x, out, depth + 1, used)
        put("]")
    else:
        if depth > 8:
            put("{...}")
            return
        put("{")
        for i, (k, x) in enumerate(v.items()):
            if i:
                put(", ")
            put(k)
            put(": ")
            _write_text(x, out, depth + 1, used)
        put("}")


def equals(a, b, depth=0, budget=None):
    # Visits at most 100 000 values; past that they count as different.
    if budget is None:
        budget = [100_000]
    if depth > 16 or budget[0] == 0:
        return False
    budget[0] -= 1
    if type_name(a) != type_name(b):
        return False
    if isinstance(a, list):
        return a is b or (len(a) == len(b) and all(equals(x, y, depth + 1, budget) for x, y in zip(a, b)))
    if isinstance(a, Map):
        return a is b or (len(a) == len(b) and all(k in b and equals(v, b[k], depth + 1, budget)
                                                   for k, v in a.items()))
    return a == b


def parse_num(s):
    """Same strict syntax as the phone: sign, digits, fraction, exponent."""
    t = s.strip(" \t\n\r\x0b\x0c")
    n, i = len(t), 0
    if i < n and t[i] in "+-":
        i += 1
    ds = i
    while i < n and "0" <= t[i] <= "9":
        i += 1
    digits = i - ds
    if i < n and t[i] == ".":
        i += 1
        fs = i
        while i < n and "0" <= t[i] <= "9":
            i += 1
        digits += i - fs
    if digits == 0:
        return None
    if i < n and t[i] in "eE":
        i += 1
        if i < n and t[i] in "+-":
            i += 1
        es = i
        while i < n and "0" <= t[i] <= "9":
            i += 1
        if i == es:
            return None
    if i != n:
        return None
    try:
        return float(t)
    except (ValueError, OverflowError):
        return None


def size(v):
    """Rough work size, for charging steps (same as the phone)."""
    if isinstance(v, str):
        return (len(v) if v.isascii() else len(v.encode("utf-8"))) // 16
    if isinstance(v, (list, Map)):
        return len(v)
    return 0


# ---------------------------------------------------------------- lexer

def lex(src):
    if len(src.encode("utf-8")) > MAX_SOURCE:
        raise WeaveError(0, "the app is too big (64 KB at most)")
    out = []
    i, line, n = 0, 1, len(src)
    while i < n:
        c = src[i]
        if c == "\n":
            line += 1
            i += 1
            continue
        if c in " \t\r":
            i += 1
            continue
        if src.startswith("//", i) or src.startswith("#!", i):
            while i < n and src[i] != "\n":
                i += 1
            continue
        if src.startswith("/*", i):
            i += 2
            while True:
                if i + 1 >= n:
                    raise WeaveError(line, "comment is not closed (missing */)")
                if src[i] == "\n":
                    line += 1
                if src[i] == "*" and src[i + 1] == "/":
                    i += 2
                    break
                i += 1
            continue
        if c.isascii() and c.isdigit() or c == "." and i + 1 < n and src[i + 1].isascii() and src[i + 1].isdigit():
            if c == "0" and i + 1 < n and src[i + 1] in "xX":
                j = i + 2
                while j < n and src[j] in "0123456789abcdefABCDEF":
                    j += 1
                if j == i + 2:
                    raise WeaveError(line, "bad hex number")
                hv = int(src[i + 2:j], 16)
                if hv > 0xFFFF_FFFF_FFFF_FFFF:
                    raise WeaveError(line, "hex number too big")
                out.append(("num", float(hv), line))
                i = j
                continue
            m = re.compile(r"\d*(\.\d+)?([eE][+-]?\d+)?").match(src, i)
            j = m.end()
            # A trailing "." without digits is not part of the number.
            out.append(("num", float(src[i:j]), line))
            i = j
            continue
        if c.isascii() and (c.isalpha() or c == "_"):
            j = i
            while j < n and src[j].isascii() and (src[j].isalnum() or src[j] == "_"):
                j += 1
            out.append(("id", src[i:j], line))
            i = j
            continue
        if c in "\"'":
            q, start_line = c, line
            i += 1
            s = []
            while True:
                if i >= n:
                    raise WeaveError(start_line, "text is not closed (missing quote)")
                ch = src[i]
                if ch == q:
                    i += 1
                    break
                if ch == "\n":
                    raise WeaveError(start_line, "text is not closed before the end of the line")
                if ch == "\\":
                    if i + 1 >= n:
                        raise WeaveError(line, "bad escape")
                    e = src[i + 1]
                    m = {"n": "\n", "t": "\t", "\\": "\\", '"': '"', "'": "'", "0": "\0"}
                    if e not in m:
                        raise WeaveError(line, "unknown escape (use \\n \\t \\\\ \\\" \\')")
                    s.append(m[e])
                    i += 2
                    continue
                s.append(ch)
                i += 1
            out.append(("str", "".join(s), line))
            continue
        for p in PUNCT:
            if src.startswith(p, i):
                out.append(("p", p, line))
                i += len(p)
                break
        else:
            raise WeaveError(line, f"unexpected character '{c}'")
    out.append(("eof", None, line))
    return out


# ---------------------------------------------------------------- parser
# Expressions are tuples: ("nil",) ("bool", b) ("num", n) ("str", s) ("var", name|slot)
# ("list", [e]) ("map", [(k, e)]) ("index", o, i) ("field", o, name)
# ("call", name, [args], callee) ("neg", e) ("not", e) ("bin", op, a, b) ("and", a, b)
# ("or", a, b) ("cond", c, a, b). Names are resolved into ["L", i] / ["G", i] lists.
# Statements are (line, kind, ...).

def describe(t):
    k, v, _ = t
    return {"num": "a number", "str": "text", "eof": "the end of the file"}.get(k) or f"'{v}'"


class Parser:
    def __init__(self, toks):
        self.t = toks
        self.pos = 0
        self.nest = 0

    def peek(self, k=0):
        return self.t[min(self.pos + k, len(self.t) - 1)]

    def line(self):
        return self.peek()[2]

    def next(self):
        t = self.t[self.pos]
        if self.pos < len(self.t) - 1:
            self.pos += 1
        return t

    def is_p(self, p):
        t = self.peek()
        return t[0] == "p" and t[1] == p

    def is_id(self, s, k=0):
        t = self.peek(k)
        return t[0] == "id" and t[1] == s

    def eat_p(self, p):
        if self.is_p(p):
            self.next()
            return True
        return False

    def eat_id(self, s):
        if self.is_id(s):
            self.next()
            return True
        return False

    def at_eof(self):
        return self.peek()[0] == "eof"

    def expect_p(self, p):
        if not self.eat_p(p):
            raise WeaveError(self.line(), f"expected '{p}' but found {describe(self.peek())}")

    def ident(self):
        t = self.peek()
        if t[0] == "id" and t[1] not in KEYWORDS:
            self.next()
            return t[1]
        raise WeaveError(self.line(), f"expected a name but found {describe(t)}")

    def enter(self):
        self.nest += 1
        if self.nest > MAX_NEST:
            raise WeaveError(self.line(), "nested too deeply")

    def program(self):
        funcs, top = [], []
        while not self.at_eof():
            if self.is_id("fn") or self.is_id("function"):
                f = self.func()
                if any(g["name"] == f["name"] for g in funcs):
                    raise WeaveError(f["line"], f"function {f['name']} is defined twice")
                funcs.append(f)
            else:
                top.append(self.stmt())
        return {"funcs": funcs, "top": top}

    def func(self):
        line = self.line()
        self.next()
        name = self.ident()
        self.expect_p("(")
        params = []
        while not self.is_p(")"):
            p = self.ident()
            if p in params:
                raise WeaveError(self.line(), f"parameter {p} appears twice")
            params.append(p)
            if not self.eat_p(","):
                break
        self.expect_p(")")
        body = self.block()
        return {"name": name, "params": params, "body": body, "line": line, "nlocals": 0}

    def block(self):
        self.enter()
        self.expect_p("{")
        out = []
        while not self.is_p("}"):
            if self.at_eof():
                raise WeaveError(self.line(), "a block is not closed (missing '}')")
            if self.is_id("fn") or self.is_id("function"):
                raise WeaveError(self.line(), "functions can only be defined at the top level")
            out.append(self.stmt())
        self.next()
        self.nest -= 1
        return out

    def new_line(self):
        return self.pos > 0 and self.t[self.pos][2] > self.t[self.pos - 1][2]

    def end_simple(self):
        if self.eat_p(";") or self.is_p("}") or self.at_eof() or self.new_line():
            return
        raise WeaveError(self.line(), f"expected ';' or a new line but found {describe(self.peek())}")

    def is_let(self, k=0):
        return self.is_id("let", k) or self.is_id("var", k) or self.is_id("const", k)

    def stmt(self):
        line = self.line()
        return (line,) + self.stmt_inner()

    def stmt_inner(self):
        if self.eat_p(";"):
            return ("expr", ("nil",))
        if self.is_let():
            s = self.let_stmt()
            self.end_simple()
            return s
        if self.eat_id("if"):
            return self.if_stmt()
        if self.eat_id("while"):
            c = self.expr()
            return ("while", c, self.block())
        if self.eat_id("for"):
            return self.for_stmt()
        if self.eat_id("return"):
            if self.is_p(";") or self.is_p("}") or self.at_eof() or self.new_line():
                v = None
            else:
                v = self.expr()
            self.end_simple()
            return ("return", v)
        if self.eat_id("break"):
            self.end_simple()
            return ("break",)
        if self.eat_id("continue"):
            self.end_simple()
            return ("continue",)
        s = self.simple()
        self.end_simple()
        return s

    def let_stmt(self):
        self.next()
        name = self.ident()
        v = self.expr() if self.eat_p("=") else None
        return ("let", [name], v)

    def simple(self):
        line = self.line()
        e = self.expr()
        ops = {"=": None, "+=": "+", "-=": "-", "*=": "*", "/=": "/", "%=": "%"}
        t = self.peek()
        if t[0] == "p" and t[1] in ("++", "--"):
            self.next()
            check_target(e, line)
            return ("assign", e, "+" if t[1] == "++" else "-", ("num", 1.0))
        if t[0] == "p" and t[1] in ops:
            self.next()
            check_target(e, line)
            return ("assign", e, ops[t[1]], self.expr())
        return ("expr", e)

    def if_stmt(self):
        arms = [(self.expr(), self.block())]
        other = None
        while True:
            if self.is_id("else") and self.is_id("if", 1) or self.is_id("elif"):
                if not self.eat_id("elif"):
                    self.next()
                    self.next()
                arms.append((self.expr(), self.block()))
            elif self.eat_id("else"):
                other = self.block()
                break
            else:
                break
        return ("if", arms, other)

    def for_stmt(self):
        paren = self.eat_p("(")
        t0, t1 = self.peek(), self.peek(1)
        is_in = (t0[0] == "id" and t1[0] == "id" and t1[1] in ("in", "of")) or \
                (self.is_let() and self.peek(2)[0] == "id" and self.peek(2)[1] in ("in", "of"))
        if is_in:
            if self.is_let():
                self.next()
            name = self.ident()
            if not (self.eat_id("in") or self.eat_id("of")):
                raise WeaveError(self.line(), "expected 'in'")
            e = self.expr()
            if paren:
                self.expect_p(")")
            return ("forin", [name], e, self.block())
        if not paren:
            raise WeaveError(self.line(), "write for (x in list) or for (init; test; step)")
        line = self.line()
        if self.is_p(";"):
            init = None
        elif self.is_let():
            init = (line,) + self.let_stmt()
        else:
            init = (line,) + self.simple()
        self.expect_p(";")
        cond = None if self.is_p(";") else self.expr()
        self.expect_p(";")
        line = self.line()
        step = None if self.is_p(")") else (line,) + self.simple()
        self.expect_p(")")
        return ("for", init, cond, step, self.block())

    def expr(self):
        self.enter()
        c = self.or_()
        if self.eat_p("?"):
            a = self.expr()
            self.expect_p(":")
            b = self.expr()
            c = ("cond", c, a, b)
        self.nest -= 1
        return c

    # Each operator in a chain counts as one level of nesting (as on the
    # phone), so `1+1+1+...` cannot build a tree deeper than MAX_NEST.
    def or_(self):
        l = self.and_()
        n0 = self.nest
        while self.eat_p("||") or self.eat_id("or"):
            self.enter()
            l = ("or", l, self.and_())
        self.nest = n0
        return l

    def and_(self):
        l = self.equality()
        n0 = self.nest
        while self.eat_p("&&") or self.eat_id("and"):
            self.enter()
            l = ("and", l, self.equality())
        self.nest = n0
        return l

    def equality(self):
        l = self.compare()
        n0 = self.nest
        while True:
            if self.eat_p("=="):
                self.eat_p("=")
                op = "=="
            elif self.eat_p("!="):
                self.eat_p("=")
                op = "!="
            else:
                self.nest = n0
                return l
            self.enter()
            l = ("bin", op, l, self.compare())

    def binary(self, ops, sub):
        l = sub()
        n0 = self.nest
        while self.peek()[0] == "p" and self.peek()[1] in ops:
            op = self.next()[1]
            self.enter()
            l = ("bin", op, l, sub())
        self.nest = n0
        return l

    def compare(self):
        return self.binary(("<", "<=", ">", ">="), self.sum)

    def sum(self):
        return self.binary(("+", "-"), self.product)

    def product(self):
        return self.binary(("*", "/", "%"), self.unary)

    def unary(self):
        if self.eat_p("-"):
            self.enter()
            e = self.unary()
            self.nest -= 1
            return ("num", -e[1]) if e[0] == "num" else ("neg", e)
        if self.eat_p("+"):
            self.enter()
            e = self.unary()
            self.nest -= 1
            return e
        if self.eat_p("!") or self.eat_id("not"):
            self.enter()
            e = self.unary()
            self.nest -= 1
            return ("not", e)
        return self.postfix()

    def postfix(self):
        e = self.primary()
        n0 = self.nest
        while True:
            if self.is_p("[") or self.is_p("."):
                self.enter()
            if self.eat_p("["):
                i = self.expr()
                self.expect_p("]")
                e = ("index", e, i)
            elif self.eat_p("."):
                t = self.next()
                if t[0] != "id":
                    raise WeaveError(self.line(), f"expected a name after '.' but found {describe(t)}")
                if self.eat_p("("):
                    args = [e]
                    self.args(args)
                    e = ["call", t[1], args, None]
                else:
                    e = ("field", e, t[1])
            else:
                self.nest = n0
                return e

    def args(self, out):
        while not self.is_p(")"):
            out.append(self.expr())
            if not self.eat_p(","):
                break
        self.expect_p(")")

    def primary(self):
        line = self.line()
        t = self.next()
        k, v, _ = t
        if k == "num":
            return ("num", v)
        if k == "str":
            return ("str", v)
        if k == "p" and v == "(":
            e = self.expr()
            self.expect_p(")")
            return e
        if k == "p" and v == "[":
            items = []
            while not self.is_p("]"):
                items.append(self.expr())
                if not self.eat_p(","):
                    break
            self.expect_p("]")
            return ("list", items)
        if k == "p" and v == "{":
            items = []
            while not self.is_p("}"):
                kt = self.next()
                if kt[0] in ("id", "str"):
                    key = kt[1]
                elif kt[0] == "num":
                    key = fmt_num(kt[1])
                else:
                    raise WeaveError(self.line(), f"expected a map key but found {describe(kt)}")
                self.expect_p(":")
                val = self.expr()
                for j, (kk, _) in enumerate(items):
                    if kk == key:
                        items[j] = (key, val)
                        break
                else:
                    if len(items) >= 1000:
                        raise WeaveError(line, "a map written out in the code can have 1000 keys at most")
                    items.append((key, val))
                if not self.eat_p(","):
                    break
            self.expect_p("}")
            return ("map", items)
        if k == "id":
            if v == "true":
                return ("bool", True)
            if v == "false":
                return ("bool", False)
            if v in ("nil", "null"):
                return ("nil",)
            if v in KEYWORDS:
                raise WeaveError(line, f"'{v}' cannot be used here")
            if self.eat_p("("):
                args = []
                self.args(args)
                return ["call", v, args, None]
            return ("var", [v])
        raise WeaveError(line, f"unexpected {describe(t)}")


def check_target(e, line):
    if e[0] not in ("var", "index", "field"):
        raise WeaveError(line, "can only assign to a variable, list[i] or map.key")


# ---------------------------------------------------------------- resolve

def collect(stmt, add):
    kind = stmt[1]
    if kind == "let":
        add(stmt[2][0])
    elif kind == "forin":
        add(stmt[2][0])
        for s in stmt[4]:
            collect(s, add)
    elif kind == "if":
        for _, b in stmt[2]:
            for s in b:
                collect(s, add)
        for s in stmt[3] or []:
            collect(s, add)
    elif kind == "while":
        for s in stmt[3]:
            collect(s, add)
    elif kind == "for":
        if stmt[2]:
            collect(stmt[2], add)
        if stmt[4]:
            collect(stmt[4], add)
        for s in stmt[5]:
            collect(s, add)


def resolve(prog):
    globals_ = {}
    for s in prog["top"]:
        collect(s, lambda n: globals_.setdefault(n, len(globals_)))
    funcs = {f["name"]: (i, len(f["params"])) for i, f in enumerate(prog["funcs"])}
    for s in prog["top"]:
        res_stmt(s, None, globals_, funcs)
    for f in prog["funcs"]:
        locals_ = {}
        for p in f["params"]:
            locals_[p] = len(locals_)
        for s in f["body"]:
            collect(s, lambda n: locals_.setdefault(n, len(locals_)))
        f["nlocals"] = len(locals_)
        for s in f["body"]:
            res_stmt(s, locals_, globals_, funcs)
    prog["nglobals"] = len(globals_)


def res_name(cell, locals_, globals_, funcs, line):
    n = cell[0]
    if not isinstance(n, str):
        return
    if locals_ is not None and n in locals_:
        cell[0] = ("L", locals_[n])
    elif n in globals_:
        cell[0] = ("G", globals_[n])
    else:
        hint = " (it is a function: call it with ())" if n in funcs else " (declare it with let)"
        raise WeaveError(line, f"unknown variable {n}{hint}")


def res_stmt(s, L, G, F):
    line, kind = s[0], s[1]
    if kind == "expr":
        res_expr(s[2], L, G, F, line)
    elif kind == "let":
        if s[3] is not None:
            res_expr(s[3], L, G, F, line)
        res_name(s[2], L, G, F, line)
    elif kind == "assign":
        res_expr(s[2], L, G, F, line)
        res_expr(s[4], L, G, F, line)
    elif kind == "if":
        for c, b in s[2]:
            res_expr(c, L, G, F, line)
            for x in b:
                res_stmt(x, L, G, F)
        for x in s[3] or []:
            res_stmt(x, L, G, F)
    elif kind == "while":
        res_expr(s[2], L, G, F, line)
        for x in s[3]:
            res_stmt(x, L, G, F)
    elif kind == "forin":
        res_name(s[2], L, G, F, line)
        res_expr(s[3], L, G, F, line)
        for x in s[4]:
            res_stmt(x, L, G, F)
    elif kind == "for":
        if s[2]:
            res_stmt(s[2], L, G, F)
        if s[3] is not None:
            res_expr(s[3], L, G, F, line)
        if s[4]:
            res_stmt(s[4], L, G, F)
        for x in s[5]:
            res_stmt(x, L, G, F)
    elif kind == "return":
        if L is None:
            raise WeaveError(line, "return is only allowed inside a function")
        if s[2] is not None:
            res_expr(s[2], L, G, F, line)


def res_expr(e, L, G, F, line):
    k = e[0]
    if k == "var":
        cell = e[1]
        n = cell[0]
        if isinstance(n, str) and not (L is not None and n in L or n in G) and n in CONSTANTS:
            cell[0] = ("C", CONSTANTS[n])
            return
        res_name(cell, L, G, F, line)
    elif k == "list":
        for x in e[1]:
            res_expr(x, L, G, F, line)
    elif k == "map":
        for _, x in e[1]:
            res_expr(x, L, G, F, line)
    elif k in ("index", "and", "or"):
        res_expr(e[1], L, G, F, line)
        res_expr(e[2], L, G, F, line)
    elif k == "bin":
        res_expr(e[2], L, G, F, line)
        res_expr(e[3], L, G, F, line)
    elif k in ("field", "neg", "not"):
        res_expr(e[1], L, G, F, line)
    elif k == "cond":
        for x in e[1:]:
            res_expr(x, L, G, F, line)
    elif k == "call":
        name, args = e[1], e[2]
        for a in args:
            res_expr(a, L, G, F, line)
        if name in F:
            i, n = F[name]
            if len(args) > n:
                raise WeaveError(line, f"{name} takes {n} argument{'' if n == 1 else 's'} but got {len(args)}")
            e[3] = ("user", i)
            return
        if name in PURE_FNS:
            e[3] = ("pure", name)
            lo, hi = PURE_FNS[name]
        elif name in HOST_FNS:
            e[3] = ("host", name)
            lo, hi = HOST_FNS[name]
        else:
            raise WeaveError(line, f"unknown function {name}")
        if not lo <= len(args) <= hi:
            want = str(lo) if lo == hi else f"{lo} to {hi}"
            raise WeaveError(line, f"{name} takes {want} arguments but got {len(args)}")


def compile_app(src):
    prog = Parser(lex(src)).program()
    resolve(prog)
    return prog


def header(src, key):
    for line in src.splitlines()[:12]:
        l = line.strip()
        if not l.startswith("//"):
            if l == "":
                continue
            break
        rest = l[2:].strip()
        if rest.startswith(key):
            v = rest[len(key):].lstrip()
            if v.startswith(":") and v[1:].strip():
                return v[1:].strip()
    return None


# ---------------------------------------------------------------- builtins

def need_num(v, f):
    if not isinstance(v, float):
        raise Fail(f"{f} needs a number, not {type_name(v)}")
    return v


def need_int(v, f):
    n = need_num(v, f)
    if not math.isfinite(n) or n != math.trunc(n):
        raise Fail(f"{f} needs a whole number, not {fmt_num(n)}")
    if not -INT_MAX <= n <= INT_MAX:
        raise Fail(f"{f} needs a number between -2147483647 and 2147483647")
    return int(n)


def need_text(v, f):
    if not isinstance(v, str):
        raise Fail(f"{f} needs text, not {type_name(v)}")
    return v


def check_len(n):
    if n > MAX_LIST:
        raise Fail(f"list too long (more than {MAX_LIST} items)")


def check_text(s):
    if len(s.encode("utf-8")) > MAX_TEXT:
        raise Fail("text too long")
    return s


def norm_index(i, n):
    j = i + n if i < 0 else i
    return j if 0 <= j < n else None


def slice_bounds(a, b, n):
    def fix(i):
        j = i + n if i < 0 else i
        return max(0, min(n, j))
    s = fix(a)
    e = n if b is None else fix(b)
    return s, max(s, e)


def compare(a, b):
    if isinstance(a, float) and isinstance(b, float) or isinstance(a, str) and isinstance(b, str):
        if isinstance(a, str):
            a, b = a.encode("utf-8"), b.encode("utf-8")
        return (a > b) - (a < b)
    raise Fail(f"cannot compare {type_name(a)} with {type_name(b)}")


class Rng:
    def __init__(self, seed):
        self.s = (seed | 1) & 0xFFFFFFFF

    def next(self):
        x = self.s or 0x9E3779B9
        x ^= (x << 13) & 0xFFFFFFFF
        x ^= x >> 17
        x ^= (x << 5) & 0xFFFFFFFF
        self.s = x
        return x

    def below(self, n):
        return (self.next() * n) >> 32


def call_pure(f, a, rng):
    if f == "len":
        if isinstance(a[0], (str, list, Map)):
            return float(len(a[0]))
        raise Fail(f"len needs text, a list or a map, not {type_name(a[0])}")
    if f == "str":
        return check_text(to_text(a[0]))
    if f in ("num", "int"):
        v = a[0]
        if isinstance(v, bool):
            r = 1.0 if v else 0.0
        elif isinstance(v, float):
            r = v
        elif isinstance(v, str):
            r = parse_num(v)
        else:
            r = None
        if r is not None and f == "int" and math.isfinite(r):
            r = float(math.trunc(r))
        return r
    if f == "is_num":
        return isinstance(a[0], float) or isinstance(a[0], str) and parse_num(a[0]) is not None
    if f == "floor":
        x = need_num(a[0], f)
        return float(math.floor(x)) if math.isfinite(x) else x
    if f == "ceil":
        x = need_num(a[0], f)
        return float(math.ceil(x)) if math.isfinite(x) else x
    if f == "round":
        x = need_num(a[0], f) + 0.5
        return float(math.floor(x)) if math.isfinite(x) else x
    if f == "abs":
        return abs(need_num(a[0], f))
    if f == "sign":
        x = need_num(a[0], f)
        return 1.0 if x > 0 else -1.0 if x < 0 else 0.0
    if f == "sqrt":
        x = need_num(a[0], f)
        return math.sqrt(x) if x >= 0 else math.nan
    if f == "pow":
        x, y = need_num(a[0], f), need_num(a[1], f)
        try:
            return float(math.pow(x, y))
        except OverflowError:
            return math.inf
        except ValueError:
            return math.nan
    if f in ("sin", "cos", "tan"):
        x = need_num(a[0], f)
        return getattr(math, f)(x) if math.isfinite(x) else math.nan
    if f == "log":
        x = need_num(a[0], f)
        return math.log(x) if x > 0 else (-math.inf if x == 0 else math.nan)
    if f == "atan2":
        return math.atan2(need_num(a[0], f), need_num(a[1], f))
    if f == "clamp":
        x, lo, hi = (need_num(v, f) for v in a)
        return lo if x < lo else hi if x > hi else x
    if f in ("min", "max"):
        items = (list(a[0]) if isinstance(a[0], list) else [a[0]]) if len(a) == 1 else list(a)
        best = None
        for v in items:
            x = need_num(v, f)
            if best is None or (f == "min") == (x < best):
                best = x
        if best is None:
            raise Fail(f"{f} of an empty list")
        return best
    if f == "rand":
        if not a:
            return rng.next() / 4294967296.0
        if len(a) == 1:
            n = need_int(a[0], f)
            if n <= 0:
                raise Fail("rand(n) needs n above 0")
            return float(rng.below(n))
        lo, hi = need_int(a[0], f), need_int(a[1], f)
        if hi < lo:
            raise Fail("rand(a, b) needs a <= b")
        return float(lo + rng.below(hi - lo + 1))
    if f == "push":
        if not isinstance(a[0], list):
            raise Fail(f"push needs a list, not {type_name(a[0])}")
        check_len(len(a[0]) + 1)
        a[0].append(a[1])
        return a[0]
    if f == "pop":
        if not isinstance(a[0], list):
            raise Fail(f"pop needs a list, not {type_name(a[0])}")
        return a[0].pop() if a[0] else None
    if f == "insert":
        if not isinstance(a[0], list):
            raise Fail(f"insert needs a list, not {type_name(a[0])}")
        n = len(a[0])
        check_len(n + 1)
        i = need_int(a[1], f)
        i = max(i + n, 0) if i < 0 else min(i, n)
        a[0].insert(i, a[2])
        return a[0]
    if f == "remove":
        if not isinstance(a[0], list):
            raise Fail(f"remove needs a list, not {type_name(a[0])}")
        n = len(a[0])
        i = need_int(a[1], f)
        j = norm_index(i, n)
        if j is None:
            raise Fail(f"remove: index {i} is outside the list (length {n})")
        return a[0].pop(j)
    if f == "contains":
        if isinstance(a[0], list):
            return any(equals(x, a[1]) for x in a[0])
        if isinstance(a[0], str):
            return to_text(a[1]) in a[0]
        if isinstance(a[0], Map):
            return to_text(a[1]) in a[0]
        raise Fail(f"contains needs a list, text or map, not {type_name(a[0])}")
    if f == "index_of":
        if isinstance(a[0], list):
            for i, x in enumerate(a[0]):
                if equals(x, a[1]):
                    return float(i)
            return -1.0
        if isinstance(a[0], str):
            return float(a[0].find(to_text(a[1])))
        raise Fail(f"index_of needs a list or text, not {type_name(a[0])}")
    if f == "slice":
        start = need_int(a[1], f)
        end = need_int(a[2], f) if len(a) > 2 and a[2] is not None else None
        if isinstance(a[0], (list, str)):
            s, e = slice_bounds(start, end, len(a[0]))
            return a[0][s:e]
        raise Fail(f"slice needs a list or text, not {type_name(a[0])}")
    if f in ("keys", "values"):
        if not isinstance(a[0], Map):
            raise Fail(f"{f} needs a map, not {type_name(a[0])}")
        return list(a[0].keys()) if f == "keys" else list(a[0].values())
    if f == "has":
        if not isinstance(a[0], Map):
            raise Fail(f"has needs a map, not {type_name(a[0])}")
        return to_text(a[1]) in a[0]
    if f == "del":
        if not isinstance(a[0], Map):
            raise Fail(f"del needs a map, not {type_name(a[0])}")
        return a[0].pop(to_text(a[1]), None)
    if f == "split":
        s = need_text(a[0], f)
        if len(a) == 1:
            parts = s.split()
        else:
            sep = need_text(a[1], f)
            parts = list(s) if sep == "" else s.split(sep)
        check_len(len(parts))
        return parts
    if f == "join":
        if not isinstance(a[0], list):
            raise Fail(f"join needs a list, not {type_name(a[0])}")
        sep = need_text(a[1], f) if len(a) > 1 else ""
        out, used = [], 0
        for i, x in enumerate(a[0]):
            t = (sep if i else "") + to_text(x)
            out.append(t)
            used += len(t.encode("utf-8"))
            if used > MAX_TEXT:
                raise Fail("text too long")
        return "".join(out)
    if f == "upper":
        return need_text(a[0], f).upper()
    if f == "lower":
        return need_text(a[0], f).lower()
    if f == "trim":
        return need_text(a[0], f).strip()
    if f == "replace":
        s = need_text(a[0], f)
        frm = to_text(a[1])
        if frm == "":
            raise Fail("replace needs something to look for")
        to = to_text(a[2])
        b, fb, tb = (len(x.encode("utf-8")) for x in (s, frm, to))
        hits = s.count(frm)
        if b - hits * fb + hits * tb > MAX_TEXT:
            raise Fail("text too long")
        return s.replace(frm, to)
    if f == "starts_with":
        return need_text(a[0], f).startswith(to_text(a[1]))
    if f == "ends_with":
        return need_text(a[0], f).endswith(to_text(a[1]))
    if f == "repeat":
        s = need_text(a[0], f)
        n = max(0, need_int(a[1], f))
        if len(s.encode("utf-8")) * n > MAX_TEXT:
            raise Fail("text too long")
        return s * n
    if f in ("pad_start", "pad_end"):
        s = to_text(a[0])
        n = max(0, min(1000, need_int(a[1], f)))
        ch = (to_text(a[2]) if len(a) > 2 else " ")[:1] or " "
        if len(s) >= n:
            return s
        pad = ch * (n - len(s))
        return pad + s if f == "pad_start" else s + pad
    if f == "fixed":
        x = need_num(a[0], f)
        d = max(0, min(10, need_int(a[1], f)))
        if not math.isfinite(x):
            return fmt_num(x)
        s = "%.*f" % (d, x)
        if s.startswith("-") and all(c in "0." for c in s[1:]):
            s = s[1:]
        return s
    if f == "range":
        if len(a) == 1:
            lo, hi, step = 0, need_int(a[0], f), 1
        elif len(a) == 2:
            lo, hi, step = need_int(a[0], f), need_int(a[1], f), 1
        else:
            lo, hi, step = need_int(a[0], f), need_int(a[1], f), need_int(a[2], f)
        if step == 0:
            raise Fail("range step cannot be 0")
        count = max(0, hi - lo + step - 1) // step if step > 0 else max(0, lo - hi - step - 1) // -step
        check_len(count)
        return [float(lo + i * step) for i in range(count)]
    if f == "sort":
        if not isinstance(a[0], list):
            raise Fail(f"sort needs a list, not {type_name(a[0])}")
        if not (all(isinstance(x, float) for x in a[0]) or all(isinstance(x, str) for x in a[0])):
            raise Fail("sort needs a list of only numbers or only text")
        a[0].sort(key=lambda x: x.encode("utf-8") if isinstance(x, str) else x)
        return a[0]
    if f == "reverse":
        if isinstance(a[0], list):
            a[0].reverse()
            return a[0]
        if isinstance(a[0], str):
            return a[0][::-1]
        raise Fail(f"reverse needs a list or text, not {type_name(a[0])}")
    if f == "type":
        return type_name(a[0])
    if f == "code":
        s = need_text(a[0], f)
        return float(ord(s[0])) if s else None
    if f == "chr":
        n = need_int(a[0], f)
        if not (0 <= n <= 0x10FFFF) or 0xD800 <= n < 0xE000:
            raise Fail("chr: not a character code")
        return chr(n)
    if f == "copy":
        if isinstance(a[0], list):
            return list(a[0])
        if isinstance(a[0], Map):
            return Map(a[0])
        return a[0]
    raise Fail(f"{f} is not available")


def binop(op, a, b):
    if op == "==":
        return equals(a, b)
    if op == "!=":
        return not equals(a, b)
    if op in ("<", "<=", ">", ">="):
        c = compare(a, b)
        return {"<": c < 0, "<=": c <= 0, ">": c > 0, ">=": c >= 0}[op]
    if op == "+":
        if isinstance(a, float) and isinstance(b, float):
            return a + b
        if isinstance(a, str) or isinstance(b, str):
            return check_text(to_text(a) + to_text(b))
        if isinstance(a, list) and isinstance(b, list):
            check_len(len(a) + len(b))
            return a + b
        raise Fail(f"cannot add {type_name(a)} and {type_name(b)}")
    if not (isinstance(a, float) and isinstance(b, float)):
        raise Fail(f"cannot use {op} on {type_name(a)} and {type_name(b)}")
    if op == "-":
        return a - b
    if op == "*":
        return a * b
    if b == 0.0:
        raise Fail("division by zero" if op == "/" else "division by zero (in %)")
    if op == "/":
        return a / b
    q = a / b
    return a - b * math.floor(q) if math.isfinite(q) else math.nan


# ---------------------------------------------------------------- interpreter

class Break(Exception):
    pass


class Continue(Exception):
    pass


class Return(Exception):
    def __init__(self, v):
        self.v = v


class Vm:
    def __init__(self, prog, host, seed=1):
        self.p = prog
        self.host = host
        self.g = [None] * prog["nglobals"]
        self.steps = 0
        self.depth = 0
        self.line = 0
        self.rng = Rng(seed)
        self.since = 0
        self.deadline = None
        self.funcs = {f["name"]: i for i, f in enumerate(prog["funcs"])}

    def has(self, name):
        return name in self.funcs

    def tick(self):
        self.charge(1)

    def charge(self, n):
        if self.steps < n:
            self.steps = 0
            raise WeaveError(self.line, "the app took too long (is a loop endless?)")
        self.steps -= n
        self.since += n
        if self.since >= 4096:
            self.since = 0
            if self.deadline is not None and time.monotonic() > self.deadline:
                raise WeaveError(self.line, f"the app is too slow to check (over {CHECK_SECONDS} s in total)")

    def run_top(self, budget=SETUP_STEPS):
        self.steps, self.depth = budget, 0
        try:
            self.block(self.p["top"], None)
        except Return:
            pass
        except (Break, Continue):
            raise WeaveError(self.line, "break or continue outside a loop")

    def call(self, name, args, budget=CALL_STEPS):
        if name not in self.funcs:
            return None
        self.steps, self.depth = budget, 0
        i = self.funcs[name]
        n = min(len(self.p["funcs"][i]["params"]), len(args))
        return self.call_user(i, list(args[:n]))

    def call_user(self, i, args):
        f = self.p["funcs"][i]
        if self.depth >= MAX_DEPTH:
            raise WeaveError(self.line, f"too many calls inside each other (in {f['name']})")
        self.tick()
        loc = args + [None] * max(0, f["nlocals"] - len(args))
        self.depth += 1
        saved = self.line
        try:
            self.block(f["body"], loc)
            return None
        except Return as r:
            return r.v
        except (Break, Continue):
            raise WeaveError(self.line, "break or continue outside a loop")
        finally:
            self.depth -= 1
            self.line = saved

    def block(self, b, loc):
        for s in b:
            self.line = s[0]
            self.tick()
            self.stmt(s, loc)

    def set_name(self, cell, loc, v):
        k, i = cell[0]
        if k == "L":
            loc[i] = v
        else:
            self.g[i] = v

    def stmt(self, s, loc):
        kind = s[1]
        if kind == "expr":
            self.eval(s[2], loc)
        elif kind == "let":
            self.set_name(s[2], loc, None if s[3] is None else self.eval(s[3], loc))
        elif kind == "assign":
            v = self.eval(s[4], loc)
            if s[3] is not None:
                old = self.eval(s[2], loc)
                v = self.wrap(binop, s[3], old, v)
            self.assign(s[2], loc, v)
        elif kind == "if":
            for c, b in s[2]:
                if truthy(self.eval(c, loc)):
                    self.block(b, loc)
                    return
            if s[3] is not None:
                self.block(s[3], loc)
        elif kind == "while":
            line = self.line
            while True:
                self.line = line
                self.tick()
                if not truthy(self.eval(s[2], loc)):
                    break
                try:
                    self.block(s[3], loc)
                except Break:
                    break
                except Continue:
                    pass
        elif kind == "forin":
            v = self.eval(s[3], loc)
            if isinstance(v, list):
                items = list(v)
            elif isinstance(v, Map):
                items = list(v.keys())
            elif isinstance(v, str):
                items = list(v)
            else:
                raise WeaveError(self.line, f"cannot loop over {type_name(v)}")
            for x in items:
                self.tick()
                self.set_name(s[2], loc, x)
                try:
                    self.block(s[4], loc)
                except Break:
                    break
                except Continue:
                    pass
        elif kind == "for":
            if s[2]:
                self.line = s[2][0]
                self.stmt(s[2], loc)
            line = self.line
            while True:
                self.line = line
                self.tick()
                if s[3] is not None and not truthy(self.eval(s[3], loc)):
                    break
                try:
                    self.block(s[5], loc)
                except Break:
                    break
                except Continue:
                    pass
                if s[4]:
                    self.line = s[4][0]
                    self.stmt(s[4], loc)
        elif kind == "return":
            raise Return(None if s[2] is None else self.eval(s[2], loc))
        elif kind == "break":
            raise Break()
        elif kind == "continue":
            raise Continue()

    def wrap(self, fn, *args):
        line = self.line
        try:
            return fn(*args)
        except Fail as e:
            raise WeaveError(line, str(e))

    def assign(self, t, loc, v):
        line = self.line
        if t[0] == "var":
            self.set_name(t[1], loc, v)
        elif t[0] == "index":
            o = self.eval(t[1], loc)
            i = self.eval(t[2], loc)
            if isinstance(o, list):
                n = self.wrap(index_num, i)
                ln = len(o)
                if n == ln:
                    if ln >= MAX_LIST:
                        raise WeaveError(line, "list too long")
                    o.append(v)
                else:
                    j = norm_index(n, ln)
                    if j is None:
                        raise WeaveError(line, f"index {n} is outside the list (length {ln})")
                    o[j] = v
            elif isinstance(o, Map):
                if len(o) >= MAX_LIST:
                    raise WeaveError(line, "map too big")
                o[to_text(i)] = v
            else:
                raise WeaveError(line, f"cannot set an item of {type_name(o)}")
        else:
            o = self.eval(t[1], loc)
            if not isinstance(o, Map):
                raise WeaveError(line, f"cannot set .{t[2]} on {type_name(o)}")
            o[t[2]] = v

    def eval(self, e, loc):
        k = e[0]
        line = self.line
        self.tick()
        if k == "num" or k == "str" or k == "bool":
            return e[1]
        if k == "nil":
            return None
        if k == "var":
            kind, i = e[1][0]
            if kind == "C":
                return i
            return loc[i] if kind == "L" else self.g[i]
        if k == "list":
            return [self.eval(x, loc) for x in e[1]]
        if k == "map":
            return Map((key, self.eval(x, loc)) for key, x in e[1])
        if k == "index":
            o = self.eval(e[1], loc)
            i = self.eval(e[2], loc)
            self.charge(size(o) if isinstance(o, str) else size(o) // 8)
            return self.wrap(index, o, i)
        if k == "field":
            o = self.eval(e[1], loc)
            return self.wrap(field, o, e[2])
        if k == "call":
            vals = [self.eval(a, loc) for a in e[2]]
            kind, ref = e[3]
            if kind == "user":
                try:
                    return self.call_user(ref, vals)
                finally:
                    self.line = line
            self.charge(sum(size(v) for v in vals) // 8)
            if kind == "pure":
                v = self.wrap(call_pure, ref, vals, self.rng)
                self.charge(size(v) // 8)
                return v
            return self.wrap(self.host.call, ref, vals)
        if k == "neg":
            v = self.eval(e[1], loc)
            if not isinstance(v, float):
                raise WeaveError(line, f"cannot negate {type_name(v)}")
            return -v
        if k == "not":
            return not truthy(self.eval(e[1], loc))
        if k == "bin":
            a = self.eval(e[2], loc)
            b = self.eval(e[3], loc)
            v = self.wrap(binop, e[1], a, b)
            self.charge(size(v) // 8)
            return v
        if k == "and":
            a = self.eval(e[1], loc)
            return self.eval(e[2], loc) if truthy(a) else a
        if k == "or":
            a = self.eval(e[1], loc)
            return a if truthy(a) else self.eval(e[2], loc)
        if k == "cond":
            return self.eval(e[2] if truthy(self.eval(e[1], loc)) else e[3], loc)
        raise WeaveError(line, "internal error")


def index_num(i):
    if isinstance(i, float):
        if math.isfinite(i) and i == math.trunc(i):
            return int(i)
        raise Fail(f"index must be a whole number, not {fmt_num(i)}")
    raise Fail(f"index must be a number, not {type_name(i)}")


def index(o, i):
    if isinstance(o, list):
        j = norm_index(index_num(i), len(o))
        return None if j is None else o[j]
    if isinstance(o, str):
        j = norm_index(index_num(i), len(o))
        return None if j is None else o[j]
    if isinstance(o, Map):
        return o.get(to_text(i))
    if o is None:
        raise Fail("cannot index nil (is a variable not set yet?)")
    raise Fail(f"cannot index {type_name(o)}")


def field(o, name):
    if isinstance(o, Map):
        if name not in o and name == "length":
            return float(len(o))
        return o.get(name)
    if isinstance(o, (list, str)) and name == "length":
        return float(len(o))
    if o is None:
        raise Fail(f"cannot read .{name} of nil (is a variable not set yet?)")
    raise Fail(f"{type_name(o)} has no .{name}")


# ---------------------------------------------------------------- test host and checker

def colour(v):
    if isinstance(v, bool):
        raise Fail("a colour is a name or 0xRRGGBB, not bool")
    if isinstance(v, float):
        if not (math.isfinite(v) and 0 <= int(v) <= 0xFFFFFF):
            raise Fail("colour numbers go from 0x000000 to 0xFFFFFF")
        return
    if isinstance(v, str):
        if v not in COLOURS:
            raise Fail(f'unknown colour "{v}" (see the list in the docs)')
        return
    if v is None:
        return
    raise Fail(f"a colour is a name or 0xRRGGBB, not {type_name(v)}")


def coord(v, f):
    if not isinstance(v, float) or not math.isfinite(v):
        raise Fail(f"{f} needs a number, not {type_name(v)}")


def json_len(v, depth=0, used=None):
    """Length of the phone's JSON for v (stops counting past MAX_JSON)."""
    if used is None:
        used = [0]
    if used[0] > MAX_JSON:
        return used[0]
    if depth > 32 or v is None:
        used[0] += 4
    elif isinstance(v, bool):
        used[0] += 4 if v else 5
    elif isinstance(v, float):
        used[0] += len(fmt_num(v)) if math.isfinite(v) and v == math.trunc(v) and abs(v) < 1e15 else \
            (len(repr(v)) if math.isfinite(v) else 4)
    elif isinstance(v, str):
        used[0] += len(v.encode("utf-8")) + 2
    elif isinstance(v, list):
        used[0] += 2 + max(0, len(v) - 1)
        for x in v:
            json_len(x, depth + 1, used)
            if used[0] > MAX_JSON:
                break
    else:
        used[0] += 2 + max(0, len(v) - 1)
        for k, x in v.items():
            used[0] += len(k.encode("utf-8")) + 3
            json_len(x, depth + 1, used)
            if used[0] > MAX_JSON:
                break
    return used[0]


def clip_area(x, y, w, h):
    """Pixels of a rectangle inside the 240x286 app area (as the phone)."""
    x0, y0 = max(x, 0), max(y, 0)
    x1, y1 = min(x + w, 240), min(y + h, 286)
    return (x1 - x0) * (y1 - y0) if x1 > x0 and y1 > y0 else 0


def ipart(v):
    return int(max(-100000.0, min(100000.0, v)))


class TestHost:
    """Stands in for the phone: checks arguments, counts drawing."""

    def __init__(self):
        self.drawing = False
        self.draws = 0
        self.texts = []
        self.data = Map()
        self.prompt = None
        self.exited = False
        self.now = 0
        self.soft = ["", "", "Back"]
        self.pixels = 0

    @staticmethod
    def cost(f, a):
        """Pixels a drawing call touches, counted the way the phone does."""
        c = [ipart(v) if isinstance(v, float) else 0 for v in a[:4]]
        if f == "clear":
            return 240 * 286
        if f == "rect":
            return clip_area(*c)
        if f == "frame":
            x, y, w, h = c
            return clip_area(x, y, w, 1) + clip_area(x, y + h - 1, w, 1) + clip_area(x, y, 1, h) + \
                clip_area(x + w - 1, y, 1, h)
        if f == "circle":
            cx, cy, r = c[0], c[1], max(0, min(400, c[2]))
            total = 0
            for dy in range(-r, r + 1):
                dx = int(math.sqrt(r * r - dy * dy))
                total += clip_area(cx - dx, cy + dy, 2 * dx + 1, 1)
            return total
        if f == "pixel":
            return 1
        if f == "line":
            return max(abs(c[2] - c[0]), abs(c[3] - c[1])) + 1
        if f == "panel":
            return 2 * clip_area(*c)
        if f == "glow":
            return clip_area(*c)
        return 0

    def call(self, f, a):
        if f in DRAW_FNS and not self.drawing:
            raise Fail(f"{f}() draws, so call it from draw()")
        n_coords = {"rect": 4, "frame": 4, "circle": 3, "pixel": 2, "line": 4, "text": 2, "label": 2,
                    "mono": 2, "big": 2, "ctext": 1, "wrap": 3, "panel": 4, "glow": 4, "menu": 1}
        for i in range(n_coords.get(f, 0)):
            coord(a[i], f)
        col = {"rect": 4, "frame": 4, "circle": 3, "pixel": 2, "line": 4, "text": 3, "label": 3, "mono": 3,
               "big": 3, "ctext": 2, "wrap": 4, "panel": 4, "glow": 4, "clear": 0}
        if f in col and len(a) > col[f]:
            colour(a[col[f]])
        if f in DRAW_FNS:
            self.draws += 1
            self.pixels += self.cost(f, a)
            if self.pixels > MAX_PIXELS:
                raise Fail("draws too much in one frame")
        if f in ("text", "label", "mono", "big", "ctext", "wrap", "title") and len(self.texts) < 200:
            self.texts.append(to_text(a[{"ctext": 1, "wrap": 3, "title": 0}.get(f, 2)]))
        if f in ("text", "label", "mono", "big"):
            return float(len(to_text(a[2])) * 7)
        if f == "wrap":
            return 1.0
        if f == "glow" and len(a) > 5:
            coord(a[5], f)
        if f == "menu":
            if not isinstance(a[1], list):
                raise Fail(f"menu needs a list of items, not {type_name(a[1])}")
            coord(a[2], f)
        if f == "text_width":
            return float(len(to_text(a[0])) * 7)
        if f == "line_height":
            return 15.0
        if f == "softkeys":
            self.soft = [to_text(a[i]) if i < len(a) and a[i] is not None else "" for i in range(3)]
        if f == "beep":
            name = to_text(a[0]) if a else "click"
            if name not in BEEPS:
                raise Fail(f'unknown sound "{name}" (use one of: {", ".join(BEEPS)})')
        if f == "exit":
            self.exited = True
        if f == "prompt":
            self.prompt = (to_text(a[0]), a[1])
        if f == "time":
            return float(self.now)
        if f == "now":
            return Map(year=2026.0, month=11.0, day=10.0, hour=18.0, minute=30.0, second=0.0, weekday=1.0)
        if f == "save":
            if json_len(a[1]) > MAX_JSON:
                raise Fail("saved data is too big (200 KB at most)")
            key = to_text(a[0])
            if len(self.data) >= 500 and key not in self.data:
                raise Fail("too many saved keys (500 at most)")
            self.data[key] = a[1]
        if f == "load":
            key = to_text(a[0])
            return self.data[key] if key in self.data else (a[1] if len(a) > 1 else None)
        return None


def check(src, keys=None):
    """Compile and test-run an app. Returns (problem or None, info dict).

    The run: setup, a frame, then each key followed by a frame, with ticks
    between them when the app has tick(), answering any text prompt."""
    info = {"name": header(src, "name"), "draws": 0}
    sys.setrecursionlimit(max(sys.getrecursionlimit(), 20000))
    try:
        prog = compile_app(src)
    except WeaveError as e:
        return str(e), info
    except (RecursionError, MemoryError):
        return "the app is nested too deeply", info
    host = TestHost()
    vm = Vm(prog, host, seed=12345)
    vm.deadline = time.monotonic() + CHECK_SECONDS
    if not vm.has("draw"):
        return "the app has no draw() function, so it would show an empty screen", info

    def frame():
        host.drawing = True
        host.pixels = 0
        try:
            vm.call("draw", [])
        finally:
            host.drawing = False

    try:
        vm.run_top()
        frame()
        seq = keys or ["ok", "down", "up", "right", "left", "5", "1", "2", "*", "#", "menu", "ok",
                       "down", "down", "ok", "3", "back"]
        for k in seq:
            if host.exited:
                break
            if host.prompt:
                _, pid = host.prompt
                host.prompt = None
                vm.call("on_text", [pid, "Test 12"])
            else:
                vm.call("key", [k])
            frame()
            if vm.has("tick"):
                for _ in range(15):
                    host.now += 33
                    vm.call("tick", [33.0])
                frame()
            host.now += 400
    except WeaveError as e:
        return str(e), info
    except RecursionError:
        return "too many calls inside each other", info
    except MemoryError:
        return "the app uses too much memory", info
    except Exception as e:   # a checker bug must not stop the builder
        return f"the checker could not run the app ({type(e).__name__})", info
    info["draws"] = host.draws
    if host.draws == 0:
        return "draw() never drew anything", info
    return None, info


def main(argv):
    if argv[1:] == ["--json"]:
        # Used by builder.py in a child process with memory/time limits.
        import json
        src = sys.stdin.buffer.read().decode("utf-8", "replace")
        problem, info = check(src)
        print(json.dumps({"problem": problem, "info": info}))
        return 0
    bad = 0
    for path in argv[1:]:
        with open(path, encoding="utf-8") as f:
            src = f.read()
        problem, info = check(src)
        print(f"{path}: {'OK' if problem is None else problem} ({info['name'] or 'no name'})")
        bad += problem is not None
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
