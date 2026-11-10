# Weave: writing apps for WeaverOS

WeaverOS runs on an itel IT9220 keypad phone: a 240x320 colour screen, a
number keypad, arrows, OK, two softkeys, Call and End keys, and a slow
Cortex-A7 CPU. Apps are one text file (`.wapp`) in **Weave**, a small
JavaScript-like language. The phone interprets it directly.

## The shape of an app

```
// name: Counter            <- the app's name, in the first lines
let count = load("count", 0)  // top-level code runs once when the app opens

fn key(k) {                 // called for every key press
  if (k == "ok") {
    count += 1
    save("count", count)
  }
  return false              // true = "I used the Back key", see below
}

fn draw() {                 // called every frame: draw the whole screen
  title("Counter")
  big(100, 100, str(count), "hot")
  softkeys("", "Add", "Back")
}
```

Functions the phone calls (all optional except `draw`):

| Function | When |
| --- | --- |
| `draw()` | Every frame. The screen is cleared to the background before each call, so draw everything every time. Only `draw` may use drawing functions. |
| `key(k)` | A key was pressed. `k` is one of `"up" "down" "left" "right" "ok" "menu"` (left softkey) `"back"` (right softkey) `"call" "*" "#" "0"`..`"9"`. Return `true` from `key("back")` if the app used it (e.g. to delete a digit); otherwise Back closes the app. The red End key always closes the app. |
| `tick(dt)` | Only if defined: every frame (~30 per second), `dt` = milliseconds since the last tick (at most 250, so a slow frame never makes things jump far). Define it only for things that move on their own (games, timers); without it the phone can sleep between key presses. |
| `on_text(id, text)` | The user finished a text entry that the app opened with `prompt(title, id)`. Not called if they cancelled. |

## Language

- Comments `// ...` and `/* ... */`. Semicolons are optional at line ends.
- Values: `nil`, `true`/`false`, numbers (64-bit floats; `12`, `1.5`, `0xFF`, `2e3`), text `"..."` or `'...'` (escapes `\n \t \\ \" \'`), lists `[1, 2, 3]`, maps `{name: "x", "two words": 2}`.
- Lists and maps are shared by reference. `==` compares contents (`[1,2] == [1,2]` is true). No automatic conversions: `1 == "1"` is false.
- Variables: `let x = 1` (also `var`/`const`, which mean the same). Every variable must be declared with `let`, at the top level (global) or inside a function (local to the whole function, wherever the `let` is, like JavaScript's `var`). Writing `let x` again for the same name just assigns it. Assigning to an undeclared name is an error, found when the app opens.
- Functions: `fn name(a, b) { ... return x }` (also `function`). Only at the top level, never inside another function. No closures, no functions as values. Missing arguments are `nil`. Recursion is limited to 24 calls deep.
- `return` with no value returns `nil`.
- Operators: `+ - * / %` (`%` follows the divisor's sign: `-1 % 5 == 4`), `== != < <= > >=` (numbers with numbers; text with text, compared character code by character code, so `"10" < "9"`), `&& || !` (also `and or not`), `cond ? a : b`, `= += -= *= /= %=`, `x++`, `x--` (statements only). In `a[i] += 1` the target expression is evaluated twice, so keep side effects out of it. `+` joins text if either side is text (`"n=" + 5` is `"n=5"`); `list + list` makes a new list. Dividing by 0 is an error.
- Truth: `nil`, `false`, `0` and `""` are false; everything else (including empty lists) is true. `a || b` gives `a` if true, else `b`.
- `if (c) { } else if (d) { } else { }`, `while (c) { }`, `for (let i = 0; i < n; i++) { }`, `for (x in list) { }` (also over a map's keys or a text's characters), `break`, `continue`, `return`. Braces are required.
- Indexing: `list[i]` (negative counts from the end; out of range reads `nil`), `text[i]` (one character), `map[key]` or `map.key` (missing is `nil`). Any of these can be assigned, also nested: `tasks[i].done = true`. `list[len(list)] = v` appends; other out-of-range writes are errors. `.length` works on lists, text and maps.
- Method style is allowed: `a.push(x)` means `push(a, x)`, `s.upper()` means `upper(s)`.
- Constants: `WIDTH` (240) and `HEIGHT` (286) are the app's drawing area; `PI`.
- An app that crashes (an error at any point) stops and shows the error with its line number. Before an app is offered, a checker opens it, draws it, presses a series of keys (arrows, OK, digits, `*`, `#`, menu, back), answers any `prompt` with "Test 12", runs `tick` and draws again after each, and reports the first error.
- Each call into the app may run about 400 000 steps (setup: 2 000 000); a step is roughly one operator, call or statement, and work on big lists or long text costs extra. One frame may draw about 3 million pixels (40 full screens). Expressions may nest about 40 levels (a chain like `a + b + c` counts one level per operator). An endless loop stops the app with an error. Lists hold at most 20 000 items, text at most 100 000 bytes, the file at most 64 KB.

## Built-in functions

Numbers: `floor(x) ceil(x) round(x)` (halves round up) `int(x)` (cuts toward 0; also parses text) `num(x)` (text to number, `nil` if not a number) `is_num(x) abs(x) sign(x) min(a, b, ...) max(...)` (or one list) `clamp(x, lo, hi) sqrt pow(a, b) sin cos tan atan2(y, x) log`, `rand()` (0 to 1), `rand(n)` (whole 0..n-1), `rand(a, b)` (whole a..b inclusive), `fixed(x, digits)` (text with that many decimals, e.g. money).

Text: `str(x)` (any value to text; whole numbers print without ".0") `len upper lower trim split(s, sep)` (no sep: split on spaces; `""`: characters) `join(list, sep) replace(s, from, to) starts_with ends_with contains(s, part) index_of(s, part)` (-1 if missing) `slice(s, start, end?)` `repeat(s, n) pad_start(x, width, ch?) pad_end(x, width, ch?) code(ch) chr(n)`.

Lists: `len push(list, v) pop(list) insert(list, i, v) remove(list, i)` (returns the item) `contains(list, v) index_of(list, v) slice(list, a, b?) sort(list)` (numbers or text; in place) `reverse(list) range(n) range(a, b) range(a, b, step) copy(list) join`.

Maps: `keys(m) values(m) has(m, key) del(m, key) copy(m) len(m)`. Keys are text (numbers become text).

Other: `type(x)` gives `"nil" "bool" "number" "text" "list" "map"`.

## Phone functions

Drawing (only inside `draw()`). Coordinates are pixels from the top-left of
the app area, which is 240 wide and 286 high (the status bar above and the
softkey bar below belong to the phone). Text `y` is the top of the text.

| Function | Does |
| --- | --- |
| `clear(colour?)` | Fill the area (default `"bg"`). Not needed: the area is already cleared each frame. |
| `rect(x, y, w, h, colour?)` / `frame(...)` | Filled / outlined rectangle. |
| `circle(x, y, r, colour?)`, `pixel(x, y, colour?)`, `line(x1, y1, x2, y2, colour?)` | Shapes. |
| `text(x, y, s, colour?)` | Body text (about 15 px high, proportional). Returns its width. |
| `label(x, y, s, colour?)` | Small pixel caps for labels (8 px). |
| `mono(x, y, s, colour?)` | 16 px monospaced digits/code. |
| `big(x, y, s, colour?)` | 32 px numbers (a display, a score, a result). About 16 px per character. |
| `ctext(y, s, colour?)` | Body text centred across the screen. |
| `wrap(x, y, w, s, colour?)` | Word-wrapped text in `w` pixels; returns the number of lines. |
| `text_width(s)`, `line_height()` | Measure body text. |
| `title(s)` | The screen title at the top (y 4 to 24), in the house style. Start content at y 30 or below. |
| `panel(x, y, w, h, colour?)` | A card with pixel corners and a hard shadow (default `"surface"`). |
| `glow(x, y, w, h, colour?, strength?)` | Additive light (strength 0-255, default 40). Use once per screen for the important thing. |
| `menu(y, items, sel)` | A list starting at `y`, row `sel` highlighted, scrolled to keep it visible. The app moves `sel` with up/down itself. |

Colours: a name, which follows the user's theme, or a number `0xRRGGBB`.
Names: `"accent"` (the theme light), `"hot"` (brighter accent), `"deep"`, `"ink"` (main text), `"dim"` (secondary text), `"bg"`, `"surface"`, `"raised"`, `"stone"`, `"ok"` (success), `"danger"` (loss), `"agent"`, `"decide"`, `"cold"`, `"ember"`, `"paper"`, `"black"`, `"white"`. Default for text and shapes: `"ink"`. Prefer the names: the phone has a dark Glowgrid look (dark world, hard pixels, one glowing thing per screen).

Everything else (allowed anywhere):

| Function | Does |
| --- | --- |
| `softkeys(left, middle?, right?)` | Labels for the bottom bar (left softkey sends `"menu"`, the middle shows what OK does, right sends `"back"`). Default `"", "", "Back"`. Keep labels short (under 8 letters). |
| `toast(s)` | A short message that floats up and fades. |
| `beep(name?)` | `"click"` (default) or a tone: `"spark" "ping" "orbit" "pixel" "chime"`. Respects silent mode. |
| `prompt(title, id, initial?)` | Open the phone's multi-tap text entry; the result arrives in `on_text(id, text)`. |
| `exit()` | Close the app. |
| `time()` | Milliseconds since the app opened. |
| `now()` | The clock: a map `{year, month, day, hour, minute, second, weekday}` (weekday 0 = Monday). |
| `save(key, value)` / `load(key, default?)` | Keep data across restarts (numbers, text, lists, maps; up to 500 keys, about 200 KB). Load once at the top level into a variable; save after each change. |

## Style for good apps

- Show the app's purpose on the first screen and say which keys do what (a short dim line, or softkeys).
- Number keys are the main input. There is no touch screen and no mouse.
- Text is about 7 px per character on average; keep lines under ~30 characters or use `wrap`.
- Keep `draw` cheap: no big loops; compute in `key`/`tick`.
- Use `big` for the main number, `title` for the heading, `panel` for cards, `menu` for lists.
- Never use network, files, camera or other features that are not listed: they do not exist.

## Example: dice

```
// name: Dice
// OK rolls. Left/Right change how many dice (1 to 4).

let count = 2
let dice = [1, 1]
let shake = 0

fn roll() {
  dice = []
  for (let i = 0; i < count; i++) { push(dice, rand(1, 6)) }
  shake = 300
  beep("pixel")
}

fn key(k) {
  if (k == "ok" || k == "5") { roll() }
  if (k == "left" && count > 1) { count -= 1; roll() }
  if (k == "right" && count < 4) { count += 1; roll() }
  return false
}

fn tick(dt) {
  if (shake > 0) { shake = max(0, shake - dt) }
}

fn face(x, y, v) {
  panel(x, y, 50, 50, "raised")
  let spots = {
    "1": [[25, 25]],
    "2": [[13, 13], [37, 37]],
    "3": [[13, 13], [25, 25], [37, 37]],
    "4": [[13, 13], [37, 13], [13, 37], [37, 37]],
    "5": [[13, 13], [37, 13], [25, 25], [13, 37], [37, 37]],
    "6": [[13, 11], [37, 11], [13, 25], [37, 25], [13, 39], [37, 39]]
  }
  for (s in spots[str(v)]) { circle(x + s[0], y + s[1], 4, "ink") }
}

fn draw() {
  title("Dice")
  let total = 0
  let x0 = 120 - (count * 58 - 8) / 2
  for (let i = 0; i < count; i++) {
    let jig = shake > 0 ? rand(-3, 3) : 0
    face(x0 + i * 58, 70 + jig, dice[i])
    total += dice[i]
  }
  label(100, 150, "Total", "dim")
  big(108, 160, str(total), "hot")
  ctext(230, "< > dice   OK roll", "dim")
  softkeys("", "Roll", "Back")
}
```

## Example: notes (text entry and saving)

```
// name: Notes
// OK adds a note, Up/Down pick one, # deletes it. Notes are saved.

let notes = load("notes", [])
let sel = 0

fn key(k) {
  if (k == "up" && sel > 0) { sel -= 1 }
  if (k == "down" && sel < len(notes) - 1) { sel += 1 }
  if (k == "ok" || k == "menu") { prompt("New note", "add") }
  if (k == "#" && len(notes) > 0) {
    remove(notes, sel)
    sel = max(0, min(sel, len(notes) - 1))
    save("notes", notes)
    toast("Note deleted")
  }
  return false
}

fn on_text(id, t) {
  if (id == "add" && trim(t) != "") {
    insert(notes, 0, trim(t))
    sel = 0
    save("notes", notes)
  }
}

fn draw() {
  title("Notes")
  if (len(notes) == 0) {
    ctext(110, "No notes yet", "dim")
    ctext(132, "Press OK to write one", "dim")
  } else {
    menu(30, notes, sel)
  }
  softkeys("New", "Add", "Back")
}
```
