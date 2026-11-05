// Run with: bun run test.js
// A tiny DOM stub so the app's script can run headlessly.
var elements = {};
global.document = {
  getElementById: function (id) {
    if (!elements[id]) elements[id] = { innerHTML: "" };
    return elements[id];
  },
  onkeydown: null
};

// Load the application script (kept in index.html, one file for the phone).
var fs = require("fs");
var html = fs.readFileSync(__dirname + "/index.html", "utf8");
var script = html.match(/<script>([\s\S]*?)<\/script>/)[1];
eval(script);

function assert(name, actual, expected) {
  if (actual !== expected) {
    throw new Error(name + ": expected " + expected + ", got " + actual);
  }
  console.log("ok   " + name + " = " + actual);
}
function reset() { clearAll(); }

reset(); handle("1"); handle("2"); handle("+"); handle("7"); handle("=");
assert("12 + 7", current, "19");
reset(); handle("9"); handle("*"); handle("8"); handle("=");
assert("9 * 8", current, "72");
reset(); handle("5"); handle("0"); handle("/"); handle("4"); handle("=");
assert("50 / 4", current, "12.5");
reset(); handle("2"); handle("0"); handle("0"); handle("%");
assert("200%", current, "2");
reset(); handle("1"); handle("2"); handle("back");
assert("backspace", current, "1");
reset(); handle("4"); handle("2"); handle("pm");
assert("sign toggle", current, "-42");
reset(); handle("5"); handle("mplus"); handle("3"); handle("mplus"); handle("mr");
assert("memory recall", current, "8");
reset(); handle("1"); handle("2"); handle("3"); handle("ce");
assert("clear entry", current, "0");
console.log("all calculator tests passed");
