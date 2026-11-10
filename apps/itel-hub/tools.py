"""Calculator, unit/currency converter, weather and news for the hub.

Only the Python standard library. Weather uses Open-Meteo, currency uses
open.er-api.com, news reads ordinary RSS/Atom feeds: none need an API key.
"""

import ast
import json
import math
import operator
import re
import threading
import time
import urllib.parse
import urllib.request
import xml.etree.ElementTree as ET

import web

# ---------------------------------------------------------------- calculator

_BIN = {ast.Add: operator.add, ast.Sub: operator.sub, ast.Mult: operator.mul,
        ast.Div: operator.truediv, ast.FloorDiv: operator.floordiv,
        ast.Mod: operator.mod, ast.Pow: operator.pow}
_UN = {ast.UAdd: operator.pos, ast.USub: operator.neg}
_FN = {"sqrt": math.sqrt, "sin": lambda x: math.sin(math.radians(x)),
       "cos": lambda x: math.cos(math.radians(x)),
       "tan": lambda x: math.tan(math.radians(x)),
       "log": math.log10, "ln": math.log, "abs": abs, "round": round,
       "exp": math.exp}
_CONST = {"pi": math.pi, "e": math.e}


class CalcError(Exception):
    pass


def calc(expr):
    """Evaluate a keypad-friendly expression. 'x' and '×' mean multiply,
    '÷' divide, '^' power, ',' is a decimal point, '%' after a number is percent."""
    e = expr.strip()
    if not e:
        raise CalcError("Type a sum, like 12*3+4")
    if len(e) > 200:
        raise CalcError("Too long.")
    e = e.replace("×", "*").replace("÷", "/").replace("^", "**").replace(",", ".")
    e = re.sub(r"(?<=[\d)\s])[xX](?=\s*[\d(])", "*", e)
    # 50% -> (50/100), but keep a % b as modulo when a number follows
    e = re.sub(r"(\d+(?:\.\d+)?)%(?!\s*[\d(])", r"(\1/100)", e)
    try:
        tree = ast.parse(e, mode="eval")
    except SyntaxError:
        raise CalcError("I can't read that sum.")
    val = _eval(tree.body)
    if isinstance(val, float):
        if math.isinf(val) or math.isnan(val):
            raise CalcError("No answer (too big or undefined).")
        if val.is_integer() and abs(val) < 1e15:
            return str(int(val))
        return f"{val:.10g}"
    return str(val)


def _eval(n):
    if isinstance(n, ast.Constant) and isinstance(n.value, (int, float)):
        return n.value
    if isinstance(n, ast.Name) and n.id in _CONST:
        return _CONST[n.id]
    if isinstance(n, ast.UnaryOp) and type(n.op) in _UN:
        return _UN[type(n.op)](_eval(n.operand))
    if isinstance(n, ast.BinOp) and type(n.op) in _BIN:
        a, b = _eval(n.left), _eval(n.right)
        if isinstance(n.op, ast.Pow) and (abs(b) > 100 or abs(a) > 1e6):
            raise CalcError("Power too big.")
        try:
            r = _BIN[type(n.op)](a, b)
            if isinstance(r, complex):
                raise CalcError("No real answer.")
            if isinstance(r, int) and abs(r) > 10**100:
                raise CalcError("Number too big.")
            return r
        except ZeroDivisionError:
            raise CalcError("Can't divide by zero.")
        except OverflowError:
            raise CalcError("Number too big.")
    if (isinstance(n, ast.Call) and isinstance(n.func, ast.Name) and n.func.id in _FN
            and len(n.args) == 1 and not n.keywords):
        try:
            return _FN[n.func.id](_eval(n.args[0]))
        except (ValueError, OverflowError, TypeError):
            raise CalcError(f"{n.func.id} can't take that number.")
    raise CalcError("Only numbers, + - * / ^ ( ) and sqrt sin cos tan log ln.")


# ---------------------------------------------------------------- converter

# factor to the base unit of each group
UNITS = {
    "Length": {"mm": 0.001, "cm": 0.01, "m": 1, "km": 1000, "in": 0.0254,
               "ft": 0.3048, "yd": 0.9144, "mi": 1609.344},
    "Weight": {"g": 0.001, "kg": 1, "t": 1000, "oz": 0.028349523125,
               "lb": 0.45359237},
    "Volume": {"ml": 0.001, "l": 1, "gal": 3.785411784, "cup": 0.24,
               "floz": 0.0295735295625},
    "Area": {"m2": 1, "km2": 1e6, "ha": 1e4, "acre": 4046.8564224,
             "feddan": 4200.83, "ft2": 0.09290304},
    "Speed": {"km/h": 1 / 3.6, "m/s": 1, "mph": 0.44704, "knot": 0.514444},
    "Data": {"KB": 1e3, "MB": 1e6, "GB": 1e9, "KiB": 1024, "MiB": 1024**2,
             "GiB": 1024**3},
    "Temp": {"C": None, "F": None, "K": None},
}


def _temp(v, f, t):
    c = v if f == "C" else (v - 32) * 5 / 9 if f == "F" else v - 273.15
    return c if t == "C" else c * 9 / 5 + 32 if t == "F" else c + 273.15


_fx = {"t": 0, "rates": None}
_fx_lock = threading.Lock()


def rates():
    with _fx_lock:
        if _fx["rates"] and time.time() - _fx["t"] < 6 * 3600:
            return _fx["rates"]
    data = json.loads(get("https://open.er-api.com/v6/latest/USD"))
    if data.get("result") != "success":
        raise web.FetchError("Currency rates are not available right now.")
    with _fx_lock:
        _fx.update(t=time.time(), rates=data["rates"])
    return data["rates"]


def fmt_num(x):
    if abs(x) >= 1e12 or (x and abs(x) < 1e-4):
        return f"{x:.4g}"
    return f"{x:,.4f}".rstrip("0").rstrip(".")


def convert(value, f, t):
    """Return a text answer. f/t are unit names or 3-letter currency codes."""
    try:
        v = float(str(value).replace(",", "."))
    except ValueError:
        raise CalcError("Type a number.")
    for group, table in UNITS.items():
        if f in table and t in table:
            r = _temp(v, f, t) if group == "Temp" else v * table[f] / table[t]
            return f"{fmt_num(v)} {f} = {fmt_num(r)} {t}"
    if any(f in tb or t in tb for tb in UNITS.values()):
        raise CalcError(f"Can't convert {f} to {t}.")
    f3, t3 = f.upper(), t.upper()
    rt = rates()
    if f3 not in rt or t3 not in rt:
        raise CalcError("Unknown unit or currency code.")
    r = v / rt[f3] * rt[t3]
    return f"{fmt_num(v)} {f3} = {fmt_num(r)} {t3}"


# ---------------------------------------------------------------- http helper

def get(url):
    web.check_url(url)
    req = urllib.request.Request(url, headers={"User-Agent": "itel-hub/1.0"})
    with web._opener.open(req, timeout=web.TIMEOUT) as r:
        return r.read(2_000_000)


# ---------------------------------------------------------------- weather

WMO = {0: "Clear", 1: "Mostly clear", 2: "Partly cloudy", 3: "Cloudy",
       45: "Fog", 48: "Fog", 51: "Light drizzle", 53: "Drizzle", 55: "Heavy drizzle",
       56: "Freezing drizzle", 57: "Freezing drizzle", 61: "Light rain", 63: "Rain",
       65: "Heavy rain", 66: "Freezing rain", 67: "Freezing rain", 71: "Light snow",
       73: "Snow", 75: "Heavy snow", 77: "Snow grains", 80: "Showers",
       81: "Showers", 82: "Heavy showers", 85: "Snow showers", 86: "Snow showers",
       95: "Thunderstorm", 96: "Thunderstorm, hail", 99: "Thunderstorm, hail"}


def weather(city):
    q = urllib.parse.urlencode({"name": city, "count": 1, "language": "en"})
    geo = json.loads(get("https://geocoding-api.open-meteo.com/v1/search?" + q))
    if not geo.get("results"):
        raise web.FetchError(f"Can't find a place called {city}.")
    g = geo["results"][0]
    q = urllib.parse.urlencode({
        "latitude": g["latitude"], "longitude": g["longitude"], "timezone": "auto",
        "current": "temperature_2m,apparent_temperature,relative_humidity_2m,"
                   "weather_code,wind_speed_10m",
        "daily": "weather_code,temperature_2m_max,temperature_2m_min,"
                 "precipitation_probability_max",
        "forecast_days": 4})
    w = json.loads(get("https://api.open-meteo.com/v1/forecast?" + q))
    c, d = w["current"], w["daily"]
    place = ", ".join(x for x in (g.get("name"), g.get("country")) if x)
    days = []
    for i, day in enumerate(d["time"]):
        label = "Today" if i == 0 else time.strftime("%a", time.strptime(day, "%Y-%m-%d"))
        days.append((label, WMO.get(d["weather_code"][i], "?"),
                     round(d["temperature_2m_min"][i]), round(d["temperature_2m_max"][i]),
                     d["precipitation_probability_max"][i]))
    return {"place": place, "now": WMO.get(c["weather_code"], "?"),
            "temp": round(c["temperature_2m"]), "feels": round(c["apparent_temperature"]),
            "hum": c["relative_humidity_2m"], "wind": round(c["wind_speed_10m"]),
            "days": days}


# ---------------------------------------------------------------- news

DEFAULT_FEEDS = [
    ["BBC World", "https://feeds.bbci.co.uk/news/world/rss.xml"],
    ["Al Jazeera", "https://www.aljazeera.com/xml/rss/all.xml"],
    ["BBC Arabic", "https://feeds.bbci.co.uk/arabic/rss.xml"],
    ["Hacker News", "https://hnrss.org/frontpage"],
]

_feed_cache = {}


def _txt(el, *names):
    for n in names:
        x = el.find(n)
        if x is not None:
            if x.text and x.text.strip():
                return x.text.strip()
            if x.get("href"):
                return x.get("href")
    return ""


def feed(url):
    """Return a list of (title, link, summary) from an RSS or Atom feed."""
    hit = _feed_cache.get(url)
    if hit and time.time() - hit[0] < 600:
        return hit[1]
    raw = get(url)
    try:
        root = ET.fromstring(raw)
    except ET.ParseError:
        raise web.FetchError("That address is not a news feed.")
    A = "{http://www.w3.org/2005/Atom}"
    items = []
    for it in root.iter("item"):
        items.append((_txt(it, "title"), _txt(it, "link"), _txt(it, "description")))
    for it in root.iter(A + "entry"):
        link = ""
        for l in it.findall(A + "link"):
            if l.get("rel", "alternate") == "alternate":
                link = l.get("href", "")
                break
        items.append((_txt(it, A + "title"), link, _txt(it, A + "summary", A + "content")))
    items = [(t, l, _strip(s)[:300]) for t, l, s in items[:40] if t]
    _feed_cache[url] = (time.time(), items)
    return items


def _strip(s):
    import html as h
    return " ".join(h.unescape(re.sub(r"<[^>]+>", " ", s or "")).split())
