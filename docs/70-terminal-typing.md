# 70. Typing in the Terminal (2026-11-18)

The Terminal (home grid > Terminal; `os/linux/tui/src/apps/term.rs`) is a
shell on a pty with a line typed on the keypad. Typing real commands
(flags, paths, pipes, quotes) took many presses; this is what makes it
quicker. Everything is in wtui, no new dependency.

## Keys

| key | does |
| --- | --- |
| digits | T9: one press per letter (`#` cycles T9, abc multi-tap, 123) |
| `0` | takes the word and types a space |
| left soft key | **Take** the word alone (no space), or **Quick** with no word |
| `<` `>` | pick another word while one is offered; else **move the cursor** in the line (with no line: scroll the output) |
| `*` | symbols, tap again for the next: `\| > & ; $ " ' ( ) <` ... |
| hold `*` | **Pieces**: a keypad of common parts, one key each |
| green, empty line | **Ask the agent** for a command |
| OK / green | run the line (OK takes the word first) |
| right soft key | delete before the cursor; hold: clear |
| Up / Down | history |
| red | clear the line; on an empty line Ctrl-C; hold: leave |

## Words that know the command

After a known command its own flags and subcommands come first. `ls`
then `1` offers `-l -la -lh`; `phoned` then `7` offers `status`,
`restart`, `start`, `stop`. With no key typed yet, the candidates row
shows the command's flags as a reminder (`ls  -l -la -lh -a -R ...`).

The table (`ARGS` in `apps/term/args.rs`) covers the busybox applets in
daily use, the card tools of `scripts/build-tools.sh` (jq, sqlite3, curl,
rsync, tmux, nano, htop, strace, sox, xz, ...) and the phone's own
programs (phoned, atc, wota, wcnctl). The command is the first word after
the last `|`, `;`, `&`, `(` or backquote, so `dmesg | grep ` offers grep's
flags; `busybox X` counts as `X`.

## Paths

`1` on its own offers `/` first (`./`, `../` and `/sdcard` are in the
dictionary too). Once
the word on the line holds a `/`, the candidates are the names in that
folder (folders end in `/` and come first, dot names last; `cd` and
`rmdir` see folders only):

- with no key typed and the cursor at the end, the folder's names come up
  by themselves as a grey suggestion; `>` / `<` cycle them, Take goes into
  a folder (and its names come up next);
- keys typed narrow them: `cd /dev/` then `7` offers `pts/ serial/ shm/ snd/`;
- `<` on the first name closes them and moves the cursor.

The folder is read once per folder (cached until the next command runs).

## Pieces (hold `*`)

| 1 `\| grep ` | 2 `\| head -n 20` | 3 `\| tail -n 20` |
| --- | --- | --- |
| 4 ` > ` | 5 ` >> ` | 6 ` 2>&1` |
| 7 `"…"` | 8 `'…'` | 9 `$(…)` |
| * ` && ` | 0 `/sdcard/` | # ` \| wc -l` |

A piece goes in at the cursor; a pair (`"…"`, `'…'`, `$(…)`) leaves the
cursor inside. A leading space is dropped where one is already.

## Ask the agent for a command

Green on an empty line opens a sheet: type what the command should do
(multi-tap, as in the Agent screen), or press green / Speak and say it
(45 s at most; OK sends, red cancels). OK asks. The request goes through
the Agent's backend (`apps/agent/store.rs`, docs/57) as a chat whose text
starts with `Shell command:`; the cloud agent answers with one command
(`scripts/phone-agent-deliver.sh ID command "<command>"`, PROMPT.md
"Shell command requests"), and the phone puts it **on the line to check
and edit. It never runs by itself.** A line being typed when the answer
comes goes to the history (Up brings it back).

While it is out, a strip above the keys says where it is, in the colours
of the Agent's chips: `Agent  Sent · waiting for the agent`, the agent's
progress note, or `No data connection · again in 0:25` (amber). Without
data the request waits on the phone and goes by itself when data is back;
the sheet says so before sending. A refusal or failure stays on the strip
until red (on an empty line) or the next command. Leaving the Terminal
does not lose it: the chat is in the Agent screen (terminal icon), a
notification says when the command is ready ("Terminal > Quick"), the next visit to the
Terminal picks up a request still out, and Quick lists the agent's last
three commands first.

Not set up (no `agent.conf`): the sheet says `Can't ask: no agent.conf`.

Each request is a whole cloud session, so expect minutes rather than
seconds (a spoken one longer: Whisper runs in the session); not measured
on the phone yet. Requests count toward the routine's 30 fires per hour.

## Checking it on the PC

`x` is a test letter for `*`, so `X` holds it (`input::key_of_letter`).
The screenshots for this change were made with
`/mnt/data/agent-scratch/rune-ui/pc.sh` and, for the Ask flow, a local
stand-in for the GitHub API (`github_api=http://127.0.0.1:PORT` in a test
`agent.conf`) that opens an issue and answers `{"state":"command", ...}`.
