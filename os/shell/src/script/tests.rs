use alloc::string::String;
use alloc::vec::Vec;

use super::*;

struct Rec(Vec<String>);
impl Host for Rec {
    fn call(&mut self, id: usize, args: &[Value]) -> Result<Value, String> {
        let name = HOST_FNS[id].0;
        let mut s = String::from(name);
        for a in args {
            s.push(' ');
            s.push_str(&a.to_text());
        }
        self.0.push(s);
        Ok(Value::Nil)
    }
}

fn run(src: &str) -> Result<Vec<String>, Error> {
    let p = compile(src)?;
    let mut vm = Vm::new(p, 1);
    let mut h = Rec(Vec::new());
    vm.run_top(&mut h, 1_000_000)?;
    vm.call(&mut h, "draw", &[], 1_000_000)?;
    Ok(h.0)
}

#[test]
fn basics() {
    let out = run(r#"
        let n = 3
        let xs = [1, 2, 3]
        let m = {a: 1, "b c": 2}
        fn draw() {
            let total = 0
            for (x in xs) { total += x }
            for (let i = 0; i < n; i++) { total = total + i }
            text(0, 0, "t=" + total + " " + m.a + m["b c"] + " " + len(xs) + " " + xs.length)
            text(0, 0, str(7 / 2) + " " + (-1 % 5) + " " + fixed(2.5, 2) + " " + (n > 2 ? "big" : "small"))
            if n == 1 { text(0, 0, "one") } else if n == 3 { text(0, 0, "three") } else { text(0, 0, "other") }
            text(0, 0, join(split("a,b,c", ","), "-") + upper("x") + slice("hello", 1, -1))
        }
    "#)
    .unwrap();
    assert_eq!(out, ["text 0 0 t=9 12 3 3", "text 0 0 3.5 4 2.50 big", "text 0 0 three", "text 0 0 a-b-cXell"]);
}

#[test]
fn errors_have_lines() {
    let e = compile("let a = 1\nfn f() {\n  b = 2\n}").unwrap_err();
    assert_eq!(e.line, 3);
    assert!(e.msg.contains("unknown variable b"));
    let e = compile("fn f() { nope(1) }").unwrap_err();
    assert!(e.msg.contains("unknown function nope"));
    let e = run("let x = 1\nfn draw() {\n  let y = x / 0\n}").unwrap_err();
    assert_eq!(e.line, 3);
    assert!(e.msg.contains("division by zero"));
}

#[test]
fn endless_loop_is_stopped() {
    let e = run("fn draw() { while (true) { } }").unwrap_err();
    assert!(e.msg.contains("too long"));
    let e = run("fn f(n) { return f(n + 1) }\nfn draw() { f(0) }").unwrap_err();
    assert!(e.msg.contains("too many calls"));
}

#[test]
fn json_round_trip() {
    let v = from_json(r#"{"a":[1,2.5,"x\né"],"b":null,"c":true}"#).unwrap();
    assert_eq!(to_json(&v).unwrap(), r#"{"a":[1,2.5,"x\né"],"b":null,"c":true}"#);
    assert!(from_json("{bad").is_none());
}

#[test]
fn header_line() {
    assert_eq!(header("// name: Tip calc\n// by agent\nlet x = 1", "name").as_deref(), Some("Tip calc"));
    assert_eq!(header("let x = 1\n// name: no", "name"), None);
}

#[test]
fn conformance_matches_python() {
    let src = include_str!("../../../../apps/weave/tests/conformance.wapp");
    let want: Vec<&str> = include_str!("../../../../apps/weave/tests/conformance.txt").lines().collect();
    let got = run(src).unwrap();
    let got: Vec<String> = got.iter().map(|s| String::from(s.strip_prefix("text 0 0 ").unwrap_or(s))).collect();
    for (i, (g, w)) in got.iter().zip(want.iter()).enumerate() {
        assert_eq!(g, w, "line {}", i + 1);
    }
    assert_eq!(got.len(), want.len());
}

#[test]
fn deep_nesting_drops_without_recursion() {
    // 50 000 levels of [[[...]]]: dropping recursively would need megabytes of stack.
    let out = run("let l = []\nfor (let i = 0; i < 50000; i++) { l = [l] }\nl = nil\nfn draw() { text(0, 0, \"ok\") }");
    assert_eq!(out.unwrap(), ["text 0 0 ok"]);
}

#[test]
fn json_keeps_full_precision() {
    let v = from_json("[0.1, 1e-7, 0.333333333333333]").unwrap();
    assert_eq!(to_json(&v).unwrap(), "[0.1,0.0000001,0.333333333333333]");
}
