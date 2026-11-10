# 37. SD card and flashlight in the hosted build

The hosted build (stock kernel kept for the radio) had no storage, so the
Agent could build an app over mobile data but not save it. It now uses the
stock file system, which is part of the UserImg (`sfs_api.c`) and which stock
has already mounted during its own start-up. The SD card is drive `E:`
(stock strings: `E:\Online_Update\tfload.pac`).

## Stock file system entries (dump efb33902, in the firmware map)

Each `*Internal` function logs its own name, which is how they were found.
The public entry is the short `b.w` stub (or small wrapper) right after it.

| Entry | Address | Call |
|---|---|---|
| SFS_CreateFile | 0x880a28c2 | (name, mode, 0, 0) -> handle, 0 = failed |
| SFS_CreateDirectory | 0x880a2994 | (name) -> 0 ok |
| SFS_DeleteFile | 0x880a2b00 | (name, 0) -> 0 ok |
| SFS_DeleteDirectory | 0x880a2b04 | (name) -> 0 ok |
| SFS_CloseFile | 0x880a322a | (handle) |
| SFS_ReadFile | 0x880a327a | (handle, buf, len, *done, 0) -> 0 ok |
| SFS_WriteFile | 0x880a32d0 | (handle, buf, len, *done, 0) -> 0 ok |
| SFS_GetFileSize | 0x880a341c | (handle, *size) -> 0 ok |
| SFS_FindFirstFile | 0x880a3420 | (pattern, find_data*) -> handle, 0 = none |
| SFS_FindNextFile | 0x880a3720 | (handle, find_data*) -> 0 ok |
| SFS_FindClose | 0x880a375e | (handle) |

Names are NUL-terminated UTF-16. Modes: 0x31 open existing for reading
(stock caller 0x8811d68a), 0x12 create new for writing, 0x22 create always.
`SFS_FIND_DATA_T` is 0x22c bytes (stock 0x880eda60): attr u16 at +0x14
(0x10 = folder), length u32 at +0x18, name u16[256] at +0x1c.

All calls run in the caller's task (P_APP) and block, as in stock's own apps.

## In WeaverOS

- `os/userimg/src/glue.c`: `wos_fs_list/size/read/write/mkdir/remove`.
- `os/userimg/src/lib.rs`: `/sdcard/...` becomes `E:\...`; Platform
  `list_dir`, `read_file`, `read_file_prefix`, `write_file`, `create_dir`,
  `copy_file`, `remove_file`. One read is capped at 192 KB because it is a
  single block from the stock heap. Removing works on files and empty folders.
- Flashlight: `wos_torch_set/get`, the same PMIC register as docs/10.

## Status

Offline: firmware map check, alignment check and the net emulation pass.
The file system calls themselves cannot be run offline. Not device-tested.
Not done: free space, hot-plug of the card, folders with more than 4096 entries.
