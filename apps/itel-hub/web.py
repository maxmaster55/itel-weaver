"""Fetch a web page on the server and turn it into tiny, plain HTML.

The phone's stock browser cannot run modern sites, so the hub fetches the page
itself, keeps the text, headings, links and simple search forms, and sends a
few kilobytes of basic HTML. Links point back through the hub.

Safety: only http/https, and never private, loopback or link-local addresses
(the server must not become a door into its own network).
"""

import gzip
import html
import ipaddress
import re
import socket
import urllib.error
import urllib.parse
import urllib.request
import zlib
from html.parser import HTMLParser

MAX_BYTES = 3_000_000
TIMEOUT = 15
PAGE_CHARS = 3500          # visible text per phone page
UA = ("Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 "
      "(KHTML, like Gecko) Chrome/124.0 Mobile Safari/537.36")

SKIP = {"script", "style", "noscript", "svg", "template", "iframe", "object",
        "canvas", "head", "button", "select", "datalist", "picture", "video", "audio"}
BLOCK = {"p", "div", "section", "article", "main", "header", "footer", "nav",
         "aside", "ul", "ol", "dl", "table", "tr", "blockquote", "pre", "figure",
         "figcaption", "form", "fieldset", "details", "summary", "address", "dd", "dt"}
HEAD = {"h1", "h2", "h3", "h4", "h5", "h6"}
VOID = {"area", "base", "br", "col", "embed", "hr", "img", "input", "link",
        "meta", "param", "source", "track", "wbr"}


class FetchError(Exception):
    pass


def normalize(text):
    """Turn what the user typed into a URL, or None if it looks like a search."""
    t = text.strip()
    if not t:
        return None
    if re.match(r"^https?://", t, re.I):
        return t
    if " " not in t and re.match(r"^[\w.-]+\.[a-z]{2,}(:\d+)?(/.*)?$", t, re.I):
        return "https://" + t
    return None


def search_url(query):
    return "https://html.duckduckgo.com/html/?" + urllib.parse.urlencode({"q": query})


def _check_host(host):
    if not host:
        raise FetchError("No host in the address.")
    try:
        infos = socket.getaddrinfo(host, None)
    except socket.gaierror:
        raise FetchError(f"Can't find the site {host}.")
    for info in infos:
        ip = ipaddress.ip_address(info[4][0].split("%")[0])
        if (ip.is_private or ip.is_loopback or ip.is_link_local or ip.is_multicast
                or ip.is_reserved or ip.is_unspecified):
            raise FetchError("That address is not allowed.")


def check_url(url):
    p = urllib.parse.urlsplit(url)
    if p.scheme not in ("http", "https"):
        raise FetchError("Only http and https addresses work.")
    _check_host(p.hostname)
    return url


class _Redirect(urllib.request.HTTPRedirectHandler):
    max_redirections = 6

    def redirect_request(self, req, fp, code, msg, headers, newurl):
        check_url(newurl)
        return super().redirect_request(req, fp, code, msg, headers, newurl)


_opener = urllib.request.build_opener(_Redirect)


def fetch(url, data=None):
    """Return (final_url, content_type, text). Raises FetchError."""
    check_url(url)
    req = urllib.request.Request(url, data=data, headers={
        "User-Agent": UA,
        "Accept": "text/html,application/xhtml+xml,text/plain;q=0.9,*/*;q=0.5",
        "Accept-Language": "en,ar;q=0.8",
        "Accept-Encoding": "gzip, deflate",
    })
    try:
        with _opener.open(req, timeout=TIMEOUT) as r:
            raw = r.read(MAX_BYTES + 1)
            final = r.geturl()
            ctype = r.headers.get("Content-Type", "")
            enc = (r.headers.get("Content-Encoding") or "").lower()
    except urllib.error.HTTPError as e:
        raise FetchError(f"The site answered {e.code} {e.reason}.")
    except urllib.error.URLError as e:
        reason = e.reason
        if isinstance(reason, FetchError):
            raise reason
        raise FetchError(f"Can't open the page: {reason}")
    except FetchError:
        raise
    except Exception as e:  # timeouts, resets, bad TLS
        raise FetchError(f"Can't open the page: {type(e).__name__}")
    if len(raw) > MAX_BYTES:
        raise FetchError("The page is too big.")
    try:
        if enc == "gzip":
            raw = gzip.decompress(raw)
        elif enc == "deflate":
            try:
                raw = zlib.decompress(raw)
            except zlib.error:
                raw = zlib.decompress(raw, -zlib.MAX_WBITS)
    except Exception:
        raise FetchError("The page came back damaged.")
    if len(raw) > 4 * MAX_BYTES:
        raise FetchError("The page is too big.")
    mime = ctype.split(";")[0].strip().lower()
    if mime and not (mime.startswith("text/") or "html" in mime or "xml" in mime):
        raise FetchError(f"This is a file ({mime}), not a page.")
    return final, mime, _decode(raw, ctype)


def _decode(raw, ctype):
    m = re.search(r"charset=([\w-]+)", ctype, re.I)
    cs = m.group(1) if m else None
    if not cs:
        m = re.search(rb"<meta[^>]+charset=[\"']?([\w-]+)", raw[:4096], re.I)
        cs = m.group(1).decode("ascii", "ignore") if m else "utf-8"
    try:
        return raw.decode(cs, "replace")
    except LookupError:
        return raw.decode("utf-8", "replace")


def unwrap(url):
    """Skip DuckDuckGo's click-tracking redirect."""
    p = urllib.parse.urlsplit(url)
    if p.hostname and p.hostname.endswith("duckduckgo.com") and p.path == "/l/":
        q = urllib.parse.parse_qs(p.query).get("uddg")
        if q:
            return q[0]
    return url


class _Simplifier(HTMLParser):
    """Collect a list of items: ("text", s) ("br",) ("head", s) ("link", n, label)
    ("form", n) ... A form's fields are kept in self.forms[n]."""

    def __init__(self, base):
        super().__init__(convert_charrefs=True)
        self.base = base
        self.out = []          # list of (kind, ...) items
        self.links = []        # absolute URLs, index = link number - 1
        self.forms = []        # {"action", "method", "fields": [(type, name, value)]}
        self.title = ""
        self._skip = 0
        self._in_title = False
        self._head = None      # heading text being collected
        self._a = None         # [href, text parts]
        self._form = None
        self._pre = 0

    # -- helpers
    def _emit(self, *item):
        if self._a is not None and item[0] == "text":
            self._a[1].append(item[1])
        elif self._head is not None and item[0] == "text":
            self._head.append(item[1])
        else:
            self.out.append(item)

    def handle_starttag(self, tag, attrs):
        a = dict(attrs)
        if tag == "title":
            self._in_title = True
            return
        if tag in SKIP:
            if tag not in VOID:
                self._skip += 1
            return
        if self._skip:
            return
        if tag in BLOCK or tag == "li":
            self.out.append(("br",))
            if tag == "li":
                self.out.append(("text", "- "))
        if tag in HEAD:
            self.out.append(("br",))
            self._head = []
        elif tag == "br":
            self.out.append(("br",))
        elif tag == "pre":
            self._pre += 1
        elif tag == "a" and a.get("href") and self._a is None:
            href = a["href"].strip()
            if not href.lower().startswith(("javascript:", "mailto:", "tel:", "#", "data:")):
                self._a = [urllib.parse.urljoin(self.base, href), []]
        elif tag == "img":
            alt = (a.get("alt") or "").strip()
            if alt and len(alt) < 80:
                self._emit("text", f"[{alt}] ")
        elif tag == "form":
            method = (a.get("method") or "get").lower()
            action = urllib.parse.urljoin(self.base, a.get("action") or self.base)
            self._form = {"action": action, "method": method, "fields": []}
        elif tag in ("input", "textarea") and self._form is not None:
            t = (a.get("type") or ("textarea" if tag == "textarea" else "text")).lower()
            name = a.get("name")
            if not name:
                return
            if t in ("text", "search", "textarea", "email", "number", "url", "tel"):
                self._form["fields"].append(("text", name, a.get("value") or ""))
            elif t == "hidden":
                self._form["fields"].append(("hidden", name, a.get("value") or ""))

    def handle_endtag(self, tag):
        if tag == "title":
            self._in_title = False
            return
        if tag in SKIP:
            if self._skip:
                self._skip -= 1
            return
        if self._skip:
            return
        if tag in HEAD and self._head is not None:
            text = " ".join("".join(self._head).split())
            self._head = None
            if text:
                self.out.append(("head", text))
            self.out.append(("br",))
        elif tag == "a" and self._a is not None:
            href, parts = self._a
            self._a = None
            label = " ".join("".join(parts).split())
            if label:
                self.links.append(unwrap(href))
                item = ("link", len(self.links), label)
                if self._head is not None:
                    self._head.append(label)
                else:
                    self.out.append(item)
        elif tag == "form" and self._form is not None:
            f = self._form
            self._form = None
            if f["method"] == "get" and any(k == "text" for k, _, _ in f["fields"]):
                self.forms.append(f)
                self.out.append(("form", len(self.forms) - 1))
        elif tag == "pre":
            self._pre = max(0, self._pre - 1)
        if tag in BLOCK or tag == "li":
            self.out.append(("br",))

    def handle_data(self, data):
        if self._in_title:
            self.title += data
            return
        if self._skip:
            return
        if self._pre:
            for i, line in enumerate(data.split("\n")):
                if i:
                    self.out.append(("br",))
                if line:
                    self._emit("text", line)
            return
        text = re.sub(r"\s+", " ", data)
        if text.strip():
            self._emit("text", text)
        elif text and self.out and self.out[-1][0] in ("text", "link"):
            self._emit("text", " ")


def simplify(base, source, mime="text/html"):
    """Return {"title", "pages": [html fragments], "links": [...], "forms": [...]}"""
    if mime == "text/plain":
        text = html.escape(source).replace("\n", "<br>")
        return {"title": base, "pages": _split_plain(text), "links": [], "forms": []}
    p = _Simplifier(base)
    try:
        p.feed(source)
        p.close()
    except Exception:
        pass
    if p._a is not None:  # unclosed <a> at the end
        p.handle_endtag("a")
    return {"title": " ".join(p.title.split()) or base,
            "pages": _paginate(p.out), "links": p.links, "forms": p.forms}


def _split_plain(text):
    return [text[i:i + PAGE_CHARS] for i in range(0, max(len(text), 1), PAGE_CHARS)]


def _paginate(items):
    """Render items to HTML fragments of about PAGE_CHARS visible characters.
    Links and forms keep markers that the server fills in per request."""
    pages, cur, count, brs = [], [], 0, 0

    def flush():
        nonlocal cur, count
        body = "".join(cur).strip()
        body = re.sub(r"^(<br>)+|(<br>)+$", "", body)
        if body:
            pages.append(body)
        cur, count = [], 0

    for it in items:
        kind = it[0]
        if kind == "br":
            if brs < 2 and cur:
                cur.append("<br>")
                brs += 1
            if count >= PAGE_CHARS:
                flush()
                brs = 0
            continue
        brs = 0
        if kind == "text":
            t = it[1]
            if not cur and not t.strip():
                continue
            # break huge text runs at word boundaries
            while count + len(t) > PAGE_CHARS * 1.3 and len(t) > 200:
                cut = t.rfind(" ", 0, max(PAGE_CHARS - count, 200))
                cut = cut if cut > 0 else max(PAGE_CHARS - count, 200)
                cur.append(html.escape(t[:cut]))
                flush()
                t = t[cut:].lstrip()
            cur.append(html.escape(t))
            count += len(t)
        elif kind == "head":
            cur.append(f"<b>{html.escape(it[1])}</b>")
            count += len(it[1])
        elif kind == "link":
            cur.append(f"\x00L{it[1]}\x00{html.escape(it[2])}\x00E\x00")
            count += len(it[2]) + 4
        elif kind == "form":
            cur.append(f"\x00F{it[1]}\x00")
            count += 40
    flush()
    return pages or ["(This page has no readable text.)"]
