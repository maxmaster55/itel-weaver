//! What the terminal offers for the word being typed, beyond the T9
//! dictionary: the common flags and subcommands of the command it follows
//! (a small table for the tools on this phone), and the names in a folder
//! when the word is a path.

use std::path::{Path, PathBuf};

/// Flags and subcommands per command, most used first. The busybox applets,
/// the card tools (scripts/build-tools.sh) and the phone's own programs.
const ARGS: &[(&str, &str)] = &[
    ("ls", "-l -la -lh -a -R -t -S -1"),
    ("cat", "-n /proc/meminfo /proc/cpuinfo"),
    ("grep", "-i -r -n -v -c -l -E -o -w -A -B"),
    ("find", "-name -iname -type -size -mtime -maxdepth -exec -delete"),
    ("tail", "-n -f -F"),
    ("head", "-n -c"),
    ("ps", "w -o"),
    ("kill", "-9 -15 -HUP -l"),
    ("killall", "-9 -HUP"),
    ("df", "-h -k"),
    ("du", "-sh -h -s -d1 -a"),
    ("free", "-m -k"),
    ("cp", "-r -a -v -f"),
    ("mv", "-f -v -i"),
    ("rm", "-r -rf -f -i -v"),
    ("mkdir", "-p"),
    ("chmod", "+x 755 644 -R"),
    ("mount", "-o remount,rw remount,ro -t"),
    ("umount", "-l -f"),
    ("ip", "addr link route neigh show dev up down"),
    ("ping", "-c -W -I 8.8.8.8 1.1.1.1"),
    ("dmesg", "-c -n"),
    ("sort", "-n -r -u -k -h"),
    ("wc", "-l -c -w"),
    ("sed", "-n -i -e -E"),
    ("awk", "-F"),
    ("tar", "-xzf -czf -tf -xf -C"),
    ("wget", "-O -q -T"),
    ("date", "-s -u +%s"),
    ("uname", "-a -r -m"),
    ("echo", "-n -e $PATH $?"),
    ("top", "-n -b -d"),
    ("watch", "-n"),
    ("netstat", "-tlnp -an -r"),
    ("nc", "-l -p -v -w"),
    ("jq", ". -r -c -s -e keys length"),
    ("sqlite3", "-header -column -csv -line .tables .schema .quit"),
    ("curl", "-s -S -L -o -O -I -v -X -H -d -m -k -u --data"),
    ("rsync", "-a -av -avz -n --delete --progress --exclude -e"),
    ("tmux", "new -s attach -t ls kill-session detach"),
    ("nano", "-w -l -m"),
    ("htop", "-d -p -u"),
    ("strace", "-f -p -e -o -s"),
    ("file", "-b -i -L"),
    ("bc", "-l -q"),
    ("sox", "-n -r -c -b stat trim"),
    ("lame", "-b -V --preset -h"),
    ("unzip", "-l -o -d -q"),
    ("xz", "-d -k -z -9 -T0 -l"),
    ("lua", "-e -i -v"),
    ("socat", "-v STDIO TCP: TCP-LISTEN:"),
    ("atc", "-q -t -i AT+CSQ AT+CREG? AT+COPS? AT+CGATT? AT+CPIN? ATI"),
    ("phoned", "status data on off reconnect log restart start stop sim2"),
    ("wota", "info read verify page -d"),
    ("wcnctl", "info probe pin irq load run hold power fm bt"),
];

/// Where the cursor is in the command line: the command of the part being
/// typed (after the last `|`, `;`, `&`, `(` or backquote) once its first word
/// is done, and the word typed so far.
#[derive(Debug, PartialEq)]
pub struct Ctx<'a> {
    pub cmd: Option<&'a str>,
    pub token: &'a str,
}

impl<'a> Ctx<'a> {
    /// `before`: the line up to the cursor.
    pub fn of(before: &'a str) -> Ctx<'a> {
        let seg = before.rfind(['|', ';', '&', '(', '`']).map_or(before, |i| &before[i + 1..]);
        let token = seg.rfind(char::is_whitespace).map_or(seg, |i| &seg[i + 1..]);
        let mut words = seg[..seg.len() - token.len()].split_whitespace();
        let mut cmd = words.next();
        if cmd == Some("busybox") {
            cmd = words.next();
        }
        Ctx { cmd, token }
    }
    /// The command's flags and subcommands (none for an unknown command).
    pub fn args(&self) -> impl Iterator<Item = &'static str> {
        let cmd = self.cmd.unwrap_or("");
        ARGS.iter().find(|(c, _)| *c == cmd).map_or("", |(_, a)| a).split(' ').filter(|a| !a.is_empty())
    }
    /// The folder the token points into, as typed ("/sdcard/", "./", "a/b/"),
    /// when it is a path.
    pub fn dir(&self) -> Option<&'a str> {
        self.token.rfind('/').map(|i| &self.token[..=i])
    }
    /// The part of the token after its folder: what names must start with.
    pub fn stem(&self) -> &'a str {
        self.dir().map_or(self.token, |d| &self.token[d.len()..])
    }
    /// Only folders make sense here.
    pub fn dirs_only(&self) -> bool {
        matches!(self.cmd, Some("cd" | "rmdir"))
    }
}

/// What each of `words` adds after `typed` (the part of the word already on
/// the line), when the keys `seq` fit it: the ones the keys spell whole
/// first, else in the order given; at most `limit`.
pub fn fitting<'a>(words: impl Iterator<Item = &'a str>, typed: &str, seq: &[u8], limit: usize) -> Vec<String> {
    let mut v: Vec<String> = words.filter_map(|w| w.strip_prefix(typed)).filter(|r| !r.is_empty() && crate::t9::fits(r, seq)).map(String::from).collect();
    v.sort_by_key(|r| r.chars().count() != seq.len());
    v.truncate(limit);
    v
}

/// The folder a typed one means, from the shell's folder `cwd`.
pub fn resolve(dir: &str, cwd: &Path) -> PathBuf {
    if let Some(rest) = dir.strip_prefix("~/") {
        PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/".into())).join(rest)
    } else {
        cwd.join(dir)
    }
}

/// The names in `dir`, folders with a `/` after them: folders first, then
/// files, dot names last, each alphabetical.
pub fn list(dir: &Path, dirs_only: bool) -> Vec<String> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut v: Vec<(bool, bool, String)> = rd
        .flatten()
        .take(400)
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            // a link to a folder counts as one (metadata follows links)
            let is_dir = std::fs::metadata(e.path()).is_ok_and(|m| m.is_dir());
            (is_dir || !dirs_only).then(|| (name.starts_with('.'), !is_dir, if is_dir { name + "/" } else { name }))
        })
        .collect();
    v.sort();
    v.into_iter().map(|x| x.2).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_command_and_the_word() {
        assert_eq!(Ctx::of("ls -l /sd"), Ctx { cmd: Some("ls"), token: "/sd" });
        assert_eq!(Ctx::of("ls "), Ctx { cmd: Some("ls"), token: "" });
        // the first word is still being typed: no command yet
        assert_eq!(Ctx::of("l"), Ctx { cmd: None, token: "l" });
        // after a pipe the next command counts
        assert_eq!(Ctx::of("dmesg | grep -i "), Ctx { cmd: Some("grep"), token: "" });
        assert_eq!(Ctx::of("echo $(cat "), Ctx { cmd: Some("cat"), token: "" });
        assert_eq!(Ctx::of("busybox tail -"), Ctx { cmd: Some("tail"), token: "-" });
        assert!(Ctx::of("phoned ").args().any(|a| a == "status"));
        assert_eq!(Ctx::of("nosuch ").args().count(), 0);
    }

    #[test]
    fn flags_by_keys() {
        // ls then 1 5: "-l" spelled whole comes before "-la", "-lh"
        assert_eq!(fitting(Ctx::of("ls ").args(), "", &[1, 5], 3), ["-l", "-la", "-lh"]);
        // phoned then 7 (p q r s): its subcommands in the table order
        assert_eq!(fitting(Ctx::of("phoned ").args(), "", &[7], 8), ["status", "reconnect", "restart", "start", "stop", "sim2"]);
        // a name partly on the line: only the rest is added
        assert_eq!(fitting(["sdcard/", "sys/"].into_iter(), "s", &[3], 8), ["dcard/"]);
        // no keys typed: everything that goes on
        assert_eq!(fitting(["bin/", "dev/"].into_iter(), "", &[], 8), ["bin/", "dev/"]);
    }

    #[test]
    fn paths() {
        let c = Ctx::of("cat /sdcard/mu");
        assert_eq!((c.dir(), c.stem()), (Some("/sdcard/"), "mu"));
        let c = Ctx::of("cd ./");
        assert_eq!((c.dir(), c.stem(), c.dirs_only()), (Some("./"), "", true));
        assert_eq!(Ctx::of("ls -la").dir(), None);
        let d = std::env::temp_dir().join(format!("wtui-args-{}", std::process::id()));
        std::fs::create_dir_all(d.join("zdir")).unwrap();
        std::fs::write(d.join("afile"), "").unwrap();
        std::fs::write(d.join(".hidden"), "").unwrap();
        assert_eq!(list(&d, false), ["zdir/", "afile", ".hidden"]);
        assert_eq!(list(&d, true), ["zdir/"]);
        assert_eq!(resolve("/tmp/", Path::new("/x")), PathBuf::from("/tmp/"));
        assert_eq!(resolve("a/", Path::new("/x")), PathBuf::from("/x/a/"));
        std::fs::remove_dir_all(d).unwrap();
    }
}
