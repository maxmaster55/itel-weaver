# Stock trace functions: signatures, id encoding, tables, hook proposal

Offline only. Scripts and tables are in /mnt/data/agent-scratch/research/trace/. Kernel addresses from
/mnt/data/agent-scratch/fulldec/part0..3.c; user image from dump/backup-20261106-093440/user.bin.

## 1. Signatures (from the decompiled bodies, 39177 call sites scanned)

All gating is done by tables the PC tool fills; mocord replaces the whole function so the gates are irrelevant.
"id" = 32-bit trace id: `id >> 20` = id module (stock asserts `(msg_index>>MAX_MSG_NBR_IN_MODULE)<=MAX_MOD_NUM`,
i.e. shift 20, max 0x200, in 0x81523192), `id & 0xFFFFF` = number inside the module.

| Addr | Name used here | C signature | Meaning / evidence | Sites |
|---|---|---|---|---|
| 0x81523192 | T_D | `int f(int level, uint id, const char *desc, ...)` | Gate: byte `[0x81C2336C + 4*(id>>20)] & 0x1F` != 0 (and `[0x81C23360]`). Builds a 204-byte packet {level, id, args...} and sends it with 0x81522FE2. `desc` is an argument-TYPE string, one letter per variadic arg, read by the loop in the body: `d i n u o` = 32-bit int (case 'd' -> LABEL_26 `*v10++`), `c C` = one 32-bit slot stored as byte, `s S` = pointer to C string, strlen+1 bytes copied (max 199 total), `f g e E G` = double (va pointer rounded up to 8: `(v10+7)&~7`), converted to float; any other letter consumes nothing. level is 16 at 2564 of 2577 sites (the rest pass the caller's own a1). Letter census over all call sites: d 2764, s 102 (almost no floats). | 2577 + 259 in the user image |
| 0x81519B5C | T_F | `int f(uint cls, uint id, const char *fmt, ...)` | Gate: bit `cls` of the bitmap `**([0x81C25DA0]+740)`; returns -1 when fmt is NULL. `fmt` is a REAL printf format (passed to vsnprintf 0x816A1C08 with a 250-byte buffer): `%d`, `%x`, `%s`, `%u`, `%p`, `%08x`; multiple values separated by byte 0x01 inside the format, e.g. `"%d\x01%d"` (verified: bytes at 0x81508928 are `25 64 01 25 64 00`). The message queued to the log task (0x80E7DCCC, queue `[0x81C25DA0]`) is {id, len, formatted text}. Census: %d 21485, %x 2044, %s 724, %u 258. | 13475 |
| 0x81519AE4 | T_0 | `int f(uint cls, uint id)` | Same bitmap gate; queues {id, 0, 0}. A pure marker ("point N reached"). | 14240 |
| 0x81519C9E | T_W | `int f(uint cls, uint id, uint n, uint w1..wn)` | Same bitmap gate. NO descriptor: n raw 32-bit words copied (loop `while v9 < a3`), packet header byte 0xC6, length 4*n+4. n is 1..5 mostly (n=1 2565, 2 2158, 4 1390, 3 1387, 5 221). The IDA call sites show only the first extra argument (r3); the rest are on the stack. Used for L1 binary dumps, class 27..34. | 8374 |
| 0x81519C18 | (not hooked yet, sibling) | `void f(uint cls, uint id_value)` | Same class-gate, packet {0xC6,..., 4 bytes}. Has callers (0x80efe338, 0x81031958, ...). Add to the hooks as T_1 (same body as T_0 but id is its 2nd arg). I did not count its sites. | ? |
| 0x812C87F4 | T_E | `uint f(uint code, int value)` | If `[0x81C22090] & 0x10`: calls 0x812C8770(112, code, value), which stores {u16 112, code, value, timestamp} into a 3960-entry ring of 16 bytes at `[0x81C22088]`. Returns `code`. NO id: `code` is an event number (e.g. 11184 = 0x2BB0 in 0x80E67... timer code, 8496 in dspintisr.c, 24598..24616 L1c ISR). Sister functions 0x812C87D2 / 0x812C87E4 call 0x812C8770 with other types (110/111; scheduler uses them, docs/48). | 493 |
| 0x816FEBE0 | T_R | `int f(uint code, uint value)` | Records {timestamp(0x8151E24E), code, value} in a 2000-entry ring of 12 bytes (index `0x81C3724C`), also calls T_E. Only 18 call sites: 0xFE20AB / 0xFE20AC in mailbox_hal.c (`0x812BA378 mbox_send(target_id,msg,w0,w1)` and `0x812BA3C4 mbox_clear(target_id)`; value = target core, GSM DSP = 2), 0xFE1000.. in sci_log.c, ip_stack_api.c, isp_service.c, nv_hwversion_adpter.c. | 18 |

Relation between `cls` and id module (verified on all 30455 numeric call sites of T_F/T_0/T_W, 0 exceptions):
`cls == (id_module - 12) / 4`. So cls 21 = id modules 96..99, 23 = 104.., 24 = 108.., 31 = 136.., 33 = 144.. The class
selects a block of four modules; it is the enable bit the PC tool sets, not extra information. For T_D `level` is
(almost) always 16 and the module comes only from the id.

Argument passing for a hook (mocord convention r0..r3 + stack at `hook_caller_sp + 16`): all four are variadic
functions whose fixed parameters are r0..r2, so the FIRST variadic value is r3 (the 4th C argument) and the rest are
`stack[0..]`. For T_D/T_F/T_0/T_W the hook signature is `(r0, r1, r2, r3)`. Double alignment: r3 lives at 4 mod 8 and the
stack arguments start 8-aligned, so a double begins at an odd slot index (slot 0 = r3, slot k = stack[k-1]); my va helper
does this.

## 2. Is there a text table? No.

Evidence:
- The format strings in the firmware are only argument formats (`"%d\x01%d"`, `"dd"`). 6186 of the T_F sites use exactly `"%d"`.
  There is no message text such as "cell search started". Per-id text is not stored.
- Looked for the id values as data: the 32-bit values of three sample ids (0x2400039, 0x100003D, 0x4C00FB7) occur 0..2 times in
  code.bin, 0 times in rw.bin, 0..1 in user.bin, i.e. only as literal-pool constants of their own call sites, not in a table.
  Ids are sequential per source file (monotone with address in 80%+ of the large files, e.g. shell_test.c 62,63,64,...; 32137
  distinct ids), so they are generated by the build, not line numbers: the text lives in the PC-side trace database
  (the Unisoc tool matches `msg_index`; the `(msg_index>>20)<=MAX_MOD_NUM` assert shows that is the intended scheme).
- The only strings that do exist in the image are assertion and printf-style text (already printed by h_printf).

What CAN be recovered (done):
1. **id -> function address -> source file.** 32137 distinct ids (32137 of the 39177 sites are T_D/T_F/T_0/T_W with a literal id; the
   rest are T_E/T_R codes or ids in variables), 893 source files, 15370 functions. Caveat: IDA treats some blobs as one big function, so
   several sites share a function address (e.g. 0x80ed497a, 0x8147730a); file name is still right, function address is coarse.
2. **id module -> component.** Because one id module covers 4-5 neighbouring source files, the module name is only a coarse label
   (see modules.tsv, purity column). Examples (id_mod: dominant file): 96/class 21: GSM layer 1 (dcwg_gsmframegen.c,
   dspintisr.c, sharedmem_proc.c, frameinstrutil.c, mphhandle.c; wins by count of ids 100663298..100667463); 104/class 23 and 108/class 24:
   L1c_* (LTE layer 1) and RR; 136..147/class 31..34: T_W dumps of WCDMA/TD layer 1 (wl1c_*) ; 76: mnphone_*; 64: esm.c. Exact file per id
   from the id table.
3. **User image**: 259 call sites, all T_D (no T_F), 256 of them with id module 7 (id 0x70002B.. = 7341995); veneer addresses
   0x880da460 (T_D), 0x880d9f40 (T_F), 0x880d9f38 (T_0), 0x880d9910 (T_E), 0x880da478 (printf). Hook works unchanged (entry
   is the kernel address behind the veneer).

Files (all in /mnt/data/agent-scratch/research/trace/):
- `scan_traces.py` : scans part0..3.c -> `trace_sites.tsv` (39177 rows: kind, function, class, id, id hex, id module, id low, enclosing function, source module, descriptor/format, number of args IDA shows) and `idmod_to_source.tsv`.
- `scan_user.py` : capstone census of the user image -> `user_sites.tsv` (run with `nix develop .#kernel -c python3`).
- `make_tables.py` : `modules.tsv` (52 id modules), `ids.tsv` (32137 ids: id, hex, module, function, source, descriptor, kinds), `ids.bin`, `funcs.tsv`.
- `make_runtime.py` : the three runtime files below.
- `mocord_trace_hooks.c` : the proposed hooks (section 3). Syntax-checked with gcc -Wall.

Runtime table sizes (what the phone would hold): `trace_mods.txt` 1 KB, `trace_files.txt` 27 KB (893 paths), `trace_ids.bin`
257 KB (32137 records of 8 bytes {u32 id; u16 file index; u16 kinds}, sorted, binary search). It is mmap'd read-only, so
only the touched pages cost RAM; with no table file the hooks still print id, module number and arguments.

## 3. Replacement hooks (full code in mocord_trace_hooks.c)

Structure (summary; the file is the authority):
- `h_tr_d(lvl, id, desc, v1)`: walks `desc` letters over a slot reader (`slot 0 = r3`, then `hook_caller_sp+16`), prints
  `D c16 id=0x2400039 m36(shell_test.c) ref_param.c 17 0x5 "text"`.
- `h_tr_f(cls, id, fmt, v1)`: formats with the existing `stock_format(out, cap, str(fmt), regs={v1}, 1)` (it already takes extra
  arguments from `hook_caller_sp+16`, so nothing new), turns 0x01 separators into spaces.
- `h_tr_0(cls,id)`, `h_tr_w(cls,id,n,v1)` (prints n<=16 words in hex), `h_tr_e(code,val)` (returns `code` as stock does),
  `h_tr_r(code,val)`.
- Table entries for `impls[]`: `{ "tr_d", h_tr_d, 0 }, { "tr_f", h_tr_f, 0 }, { "tr_0", h_tr_0, 0 }, { "tr_w", h_tr_w, 0 }, { "tr_e", h_tr_e, 0 }, { "tr_r", h_tr_r, 0 }`
  and in mocord_prep.py HOOKS: 0x81523192:"tr_d", 0x81519B5C:"tr_f", 0x81519AE4:"tr_0", 0x81519C9E:"tr_w", 0x812C87F4:"tr_e", 0x816FEBE0:"tr_r"
  (+ 0x81519C18:"tr_1" if wanted). Keep `h_trace` for rollback.
- Filter: env `MOCORD_TRACE` = `all` | `none` | `76,96-111,-104` (id modules; a list starting with `-` removes from "all"). Rate
  limit: `MOCORD_TRACE_RATE` lines per module per second (default 100, 0 = unlimited); at each new second a line `tr: mod N: K lines suppressed` is printed.
  T_E uses one shared bucket (module slot 511), T_R uses module 15.
  Layer 1 only: `MOCORD_TRACE=96-99,104-111` (GSM class 21 = 96..99; L1c = 104/108 blocks), or start with `none` and add.
- Not done and needed if the hooks run inside IRQ context: the existing h_printf already prints from stock threads; the hooks are also reachable from
  stock ISR handlers (L1c_DSPIsr posts T_E/T_F). `printf` there is the same risk h_printf already takes; if it shows up as a deadlock
  queue lines into a small ring in IRQ context (system state `*(u32*)0x81C21F94 != 0`) and print them from the next thread-context hook call.
  I did not implement that (cannot test offline).

## 4. Layer 1 and mailbox visibility

- GSM layer 1 uses the same functions: id module 96 (class 21) gets the T_F/T_0 traffic of `dcwg_gsmframegen.c` (about 45 sites,
  e.g. ids 100663298, 100663303..100663320), `dspintisr.c` (0x8117F9F6: ids 100663972.., DSP response handler: `%d`/`%x`, and T_E code 8496),
  `sharedmem_proc.c`, `frameinstrutil.c` (T_F 80, T_0 19, T_E 2), `cellsyncinfo.c` (88 T_F), `mphhandle.c` (T_E 34 sites, measurement
  results), `gsmframegen.c`, `dmwggsmframegen.c`, `rxlevmon.c`, `voice_process.c`. These are T_F/T_0 with real format strings
  (arguments are decoded by `%d/%x`), and T_E event codes; there is no GSM-specific trace function.
- L1c (the other layer, LTE/W-TD, docs/46 section 6) uses T_W (binary dumps, classes 30..34 = id modules 132..147:
  wl1c_meas*.c, wl1c_srch*.c, wl1c_xdsp*.c, wl1c_chan.c, wl1c_tx/rx.c) plus L1c_*.c, L1c_DSPIsr.c (T_E 12, T_F 12, T_D 0). T_W's words
  are the raw measurement and command values; there is no field name, only the module/file and the id.
- DSP command mailbox: the visible thing is not a trace but `0x812BA378 mbox_send(target_id, msg, w0, w1)` (asserts msg == 0
  MBOX_DSP_CMD; target 2 = GSM DSP, 3 = LTE DSP; stores w0/w1 in the outbox words, then 0x816FEE06(core, 0x812D9DB2, core) raises the
  interrupt) and `0x812BA3C4 mbox_clear(target_id)`. Callers: 0x80FDF5B8, 0x80FDF624, 0x811ECF80 (GSM, docs/44), 0x8167FE36 (LTE).
  Suggestion: hook these two directly with `printf("mbox send core=%u w0=%#x w1=%#x")` instead of relying on T_R (the T_R records exist, but are
  only (code,value) and filtered by the "R" bucket); they are small and not hot.
- Frame instructions: written by ~107 places (docs/44) into shared memory, not through a trace call. The trace calls show the generator
  (dcwg_gsmframegen.c / frameinstrutil.c ids above), not the 36-byte instruction itself. To see the instruction, hook the queue write
  (the function the driver mirrors in gsmdsp_driver_check.py, `0x81476420` area, sharedmem_proc.c) -- not analysed here.
- DSP responses: `dspintisr.c` 0x8117F9F6 traces with module 96 ids 100663972..100667463, so `MOCORD_TRACE=96` shows them (argument values only).

## 5. Not determined

- The text of any trace (it is not in the firmware; needs the PC tool's database, which was not found offline).
- The exact function (not only the file) for sites inside IDA mega-functions; the site address inside the function is not in the decompiler output.
- What the 16-bit event numbers of T_E (e.g. 11184, 8496, 43947, 65244) mean; no name table either (the ring is a stock-internal debug trace).
- The id module names are only labels derived from file names (modules mix 3..5 files; purity 0.11..1.00 in modules.tsv).
- 0x81519C18's call-site count and the "level" byte table at 0x81C2336C values at run time (needs the phone; not touched).
- Behaviour of the hooks on the phone (only syntax-checked, selftest main exists but I did not run it on ARM).
