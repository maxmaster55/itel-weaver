"""Fetch a web page on the server and turn it into tiny, plain HTML.

The phone's stock browser cannot run modern sites, so the hub fetches the page
itself, keeps the text, headings, links and simple search forms, and sends a
few kilobytes of basic HTML. Links point back through the hub.

Safety: only http/https, and never private, loopback or link-local addresses
(the server must not become a door into its own network).
"""

import html
import http.client
import ipaddress
import re
import socket
import urllib.error
import urllib.parse
import urllib.request
import time
import zlib
from html.parser import HTMLParser

MAX_BYTES = 3_000_000
TIMEOUT = 15
PAGE_CHARS = 3500          # visible text per phone page
MAX_LINKS = 2000
MAX_PAGES = 60
DEADLINE = 25              # seconds for the whole download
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
        _check_ip(info[4][0])


_NAT64 = ipaddress.ip_network("64:ff9b::/96")


def _check_ip(addr):
    ip = ipaddress.ip_address(addr.split("%")[0])
    if ip.version == 6:
        inner = ip.ipv4_mapped or ip.sixtofour
        if inner is None and ip in _NAT64:
            inner = ipaddress.IPv4Address(int(ip) & 0xFFFFFFFF)
        if inner is not None:
            ip = inner
    if not ip.is_global or ip.is_multicast or (ip.version == 6 and ip.is_site_local):
        raise FetchError("That address is not allowed.")


def quote_url(url):
    """Percent-encode spaces and non-ASCII so urllib can send the URL."""
    p = urllib.parse.urlsplit(url.strip())
    host = p.hostname or ""
    try:
        host.encode("ascii")
    except UnicodeEncodeError:
        try:
            netloc = p.netloc.replace(host, host.encode("idna").decode("ascii"))
            p = p._replace(netloc=netloc)
        except UnicodeError:
            raise FetchError("That site name is not valid.")
    safe = "%/:=&?~+!$,;'@()*[]-._"
    return urllib.parse.urlunsplit(p._replace(
        path=urllib.parse.quote(p.path, safe=safe),
        query=urllib.parse.quote(p.query, safe=safe), fragment=""))


def check_url(url):
    p = urllib.parse.urlsplit(url)
    if p.scheme not in ("http", "https"):
        raise FetchError("Only http and https addresses work.")
    _check_host(p.hostname)
    return url


class _Redirect(urllib.request.HTTPRedirectHandler):
    max_redirections = 6

    def redirect_request(self, req, fp, code, msg, headers, newurl):
        newurl = quote_url(newurl)
        check_url(newurl)
        return super().redirect_request(req, fp, code, msg, headers, newurl)


# Check the address actually connected to, so a DNS answer that changes
# between the check and the connect (rebinding) can't reach private hosts.
class _CheckedHTTP(http.client.HTTPConnection):
    def connect(self):
        super().connect()
        _check_ip(self.sock.getpeername()[0])


class _CheckedHTTPS(http.client.HTTPSConnection):
    def connect(self):
        super().connect()
        _check_ip(self.sock.getpeername()[0])


class _HTTPHandler(urllib.request.HTTPHandler):
    def http_open(self, req):
        return self.do_open(_CheckedHTTP, req)


class _HTTPSHandler(urllib.request.HTTPSHandler):
    def https_open(self, req):
        return self.do_open(_CheckedHTTPS, req, context=self._context)


# No proxies: the checks above must see the real server.
_opener = urllib.request.build_opener(urllib.request.ProxyHandler({}), _HTTPHandler,
                                      _HTTPSHandler, _Redirect)


def read_limited(r, limit):
    """Read at most limit+1 bytes, giving up after DEADLINE seconds overall."""
    end, parts, n = time.monotonic() + DEADLINE, [], 0
    while n <= limit:
        if time.monotonic() > end:
            raise FetchError("The site is too slow.")
        chunk = r.read(min(65536, limit + 1 - n))
        if not chunk:
            break
        parts.append(chunk)
        n += len(chunk)
    return b"".join(parts)


def _inflate(raw, enc, limit):
    if enc == "gzip":
        d = zlib.decompressobj(16 + zlib.MAX_WBITS)
    else:
        d = zlib.decompressobj()
        try:
            out = d.decompress(raw, limit + 1)
        except zlib.error:
            d = zlib.decompressobj(-zlib.MAX_WBITS)
        else:
            if len(out) > limit or d.unconsumed_tail:
                raise FetchError("The page is too big.")
            return out
    out = d.decompress(raw, limit + 1)
    if len(out) > limit or d.unconsumed_tail:
        raise FetchError("The page is too big.")
    return out


def fetch(url, data=None):
    """Return (final_url, content_type, text). Raises FetchError."""
    url = quote_url(url)
    check_url(url)
    req = urllib.request.Request(url, data=data, headers={
        "User-Agent": UA,
        "Accept": "text/html,application/xhtml+xml,text/plain;q=0.9,*/*;q=0.5",
        "Accept-Language": "en,ar;q=0.8",
        "Accept-Encoding": "gzip, deflate",
    })
    try:
        with _opener.open(req, timeout=TIMEOUT) as r:
            raw = read_limited(r, MAX_BYTES)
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
    if enc in ("gzip", "deflate"):
        try:
            raw = _inflate(raw, enc, 4 * MAX_BYTES)
        except zlib.error:
            raise FetchError("The page came back damaged.")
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
        text = raw.decode(cs, "replace")
    except LookupError:
        text = raw.decode("utf-8", "replace")
    return clean(text)


def clean(text):
    """Drop NULs (used as markers below) and lone surrogates."""
    return text.replace("\x00", "").encode("utf-8", "replace").decode("utf-8")


def unwrap(url):
    """Skip DuckDuckGo's click-tracking redirect."""
    p = urllib.parse.urlsplit(url)
    if p.hostname and p.hostname.endswith("duckduckgo.com") and p.path == "/l/":
        q = urllib.parse.parse_qs(p.query).get("uddg")
        if q:
            return q[0]
    return url


class _Simplifier(HTMLParser):
    """Collect a list of items: ("text", s) ("br",) ("bold", on) ("link", n, label)
    ("form", n). A form's fields are kept in self.forms[n]."""

    def __init__(self, base):
        super().__init__(convert_charrefs=True)
        self.base = base
        self.out = []          # list of (kind, ...) items
        self.links = []        # absolute URLs, index = link number - 1
        self.forms = []        # {"action", "method", "fields": [(type, name, value)]}
        self.title = ""
        self._skip = 0
        self._in_title = False
        self._head = False     # inside h1..h6
        self._a = None         # [href, text parts]
        self._form = None
        self._pre = 0

    def _emit(self, *item):
        if self._a is not None and item[0] == "text":
            self._a[1].append(item[1])
        else:
            self.out.append(item)

    def _end_head(self):
        if self._head:
            self._head = False
            self.out.append(("bold", False))
            self.out.append(("br",))

    def handle_starttag(self, tag, attrs):
        a = {k: (v or "") for k, v in attrs}
        if tag == "body":
            # a <head> or <title> left open (valid HTML5) must not hide the page
            self._skip, self._in_title = 0, False
            return
        if tag == "title":
            self._in_title = True
            return
        if self._in_title and (tag in BLOCK or tag in HEAD or tag in ("a", "br", "li")):
            self._in_title = False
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
            self._end_head()
            self.out.append(("br",))
            self.out.append(("bold", True))
            self._head = True
        elif tag == "br":
            self.out.append(("br",))
        elif tag == "pre":
            self._pre += 1
        elif tag == "a":
            if self._a is not None:      # <a> never closed: end it here
                self.handle_endtag("a")
            href = a.get("href", "").strip()
            if href and not href.lower().startswith(
                    ("javascript:", "mailto:", "tel:", "#", "data:")):
                self._a = [urllib.parse.urljoin(self.base, href), []]
        elif tag == "img":
            alt = clean(a.get("alt", "")).strip()
            if alt and len(alt) < 80:
                self._emit("text", f"[{alt}] ")
        elif tag == "form":
            method = a.get("method", "get").lower() or "get"
            action = urllib.parse.urljoin(self.base, a.get("action") or self.base)
            self._form = {"action": action, "method": method, "fields": []}
        elif tag in ("input", "textarea") and self._form is not None:
            t = (a.get("type") or ("textarea" if tag == "textarea" else "text")).lower()
            name = a.get("name")
            if not name:
                return
            if t in ("text", "search", "textarea", "email", "number", "url", "tel"):
                self._form["fields"].append(("text", name, a.get("value", "")))
            elif t == "hidden":
                self._form["fields"].append(("hidden", name, a.get("value", "")))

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
        if tag in HEAD:
            if self._a is not None:
                self.handle_endtag("a")
            self._end_head()
        elif tag == "a" and self._a is not None:
            href, parts = self._a
            self._a = None
            label = " ".join("".join(parts).split())
            if label:
                if len(self.links) < MAX_LINKS:
                    self.links.append(unwrap(href))
                    self.out.append(("link", len(self.links), label))
                else:
                    self.out.append(("text", label))
        elif tag == "form" and self._form is not None:
            f = self._form
            self._form = None
            if (f["method"] == "get" and len(self.forms) < 20
                    and any(k == "text" for k, _, _ in f["fields"])):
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
    source = clean(source)
    if mime == "text/plain":
        return {"title": base, "pages": _split_plain(source), "links": [], "forms": []}
    p = _parse(base, source)
    if p._in_title:
        # <title> never closed: the parser read the whole page as the title.
        # Close it before the first tag after it and parse again.
        m = re.search(r"<title[^>]*>[^<]*", source, re.I)
        if m:
            p = _parse(base, source[:m.end()] + "</title>" + source[m.end():])
    if p._a is not None:  # unclosed <a> at the end
        p.handle_endtag("a")
    p._end_head()
    return {"title": " ".join(p.title.split())[:200] or base,
            "pages": _paginate(p.out), "links": p.links, "forms": p.forms}


def _parse(base, source):
    p = _Simplifier(base)
    try:
        p.feed(source)
        p.close()
    except Exception:
        pass
    return p


def _split_plain(text):
    """Split raw text near PAGE_CHARS at line or word breaks, then escape."""
    pages = []
    while text and len(pages) < MAX_PAGES:
        if len(text) <= PAGE_CHARS:
            cut = len(text)
        else:
            cut = text.rfind("\n", PAGE_CHARS // 2, PAGE_CHARS)
            if cut < 0:
                cut = text.rfind(" ", PAGE_CHARS // 2, PAGE_CHARS)
            if cut < 0:
                cut = PAGE_CHARS
        pages.append(html.escape(text[:cut].strip("\n")).replace("\n", "<br>"))
        text = text[cut:]
    return [p for p in pages if p] or ["(This page has no readable text.)"]


def _paginate(items):
    """Render items to HTML fragments of about PAGE_CHARS visible characters.
    Links and forms keep NUL markers that the server fills in per request
    (page text has had every NUL removed, so markers can't be forged)."""
    pages, cur, count, brs, bold = [], [], 0, 0, False

    def flush():
        nonlocal cur, count
        if bold:
            cur.append("</b>")
        body = "".join(cur).strip()
        body = re.sub(r"^(<br>)+|(<br>)+$", "", body)
        body = body.replace("<b></b>", "")
        if body and len(pages) < MAX_PAGES:
            pages.append(body)
        cur, count = (["<b>"] if bold else []), 0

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
        if kind == "bold":
            if it[1] != bold:
                cur.append("<b>" if it[1] else "</b>")
                bold = it[1]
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
        elif kind == "link":
            cur.append(f"\x00L{it[1]}\x00{html.escape(it[2])}\x00E\x00")
            count += len(it[2]) + 4
        elif kind == "form":
            cur.append(f"\x00F{it[1]}\x00")
            count += 40
    flush()
    return pages or ["(This page has no readable text.)"]
