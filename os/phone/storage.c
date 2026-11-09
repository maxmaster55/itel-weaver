/* WeaverOS microSD filesystem: native FAT12/16/32 and exFAT, on SDIO0.
 * This adapter addresses only the removable card, never internal flash. */
#include <stdint.h>
#include <stddef.h>
#include <string.h>
#include <stdio.h>
#include "sdio.h"
#include "ff.h"
#include "diskio.h"

static FATFS volume;
static int disk_ready, mount_result = FR_NOT_READY;
/* 512-aligned: one DMA block never crosses the controller's 4 KiB SDMA
 * boundary, and no other variable shares its 64-byte cache lines. */
static uint8_t bounce[512] __attribute__((aligned(512)));
static char diag_text[160];
static uint32_t last_probe_ms;
extern uint32_t sys_timer_ms(void);
static uint8_t copy_buffer[4096];
static unsigned operation_budget;
#define PATH_CAPACITY 1024
extern uint32_t wos_fat_time(void);

/* The only namespace is an absolute path on the removable microSD. Reject
 * FatFs drive prefixes and dot/space aliases before any mutation. */
static FRESULT storage_path(char out[PATH_CAPACITY], const char *path) {
    size_t used = 1;
    if (!path || *path != '/') return FR_INVALID_NAME;
    out[0] = '/';
    while (*path) {
        const char *start;
        size_t size;
        while (*path == '/') path++;
        if (!*path) break;
        start = path;
        while (*path && *path != '/') {
            unsigned char ch = (unsigned char)*path++;
            if (ch < 32 || ch == ':' || ch == '\\') return FR_INVALID_NAME;
        }
        size = (size_t)(path - start);
        if (start[size - 1] == '.' || start[size - 1] == ' ') return FR_INVALID_NAME;
        if (used > 1) {
            if (used + 1 >= PATH_CAPACITY) return FR_INVALID_NAME;
            out[used++] = '/';
        }
        if (size >= PATH_CAPACITY - used) return FR_INVALID_NAME;
        memcpy(out + used, start, size);
        used += size;
    }
    out[used] = 0;
    return FR_OK;
}

DWORD get_fattime(void) { return wos_fat_time(); }
DSTATUS disk_status(BYTE drive) { return drive || !disk_ready ? STA_NOINIT : 0; }
DSTATUS disk_initialize(BYTE drive) { return disk_status(drive); }
DRESULT disk_read(BYTE drive, BYTE *buffer, LBA_t sector, UINT count) {
    if (drive || !disk_ready) return RES_NOTRDY;
    if (!buffer || !count || sector > UINT32_MAX - (count - 1)) return RES_PARERR;
    while (count--) {
        if (sdio_read_block((uint32_t)sector++, bounce)) return RES_ERROR;
        memcpy(buffer, bounce, 512); buffer += 512;
    }
    return RES_OK;
}
DRESULT disk_write(BYTE drive, const BYTE *buffer, LBA_t sector, UINT count) {
    if (drive || !disk_ready) return RES_NOTRDY;
    if (!buffer || !count || sector > UINT32_MAX - (count - 1)) return RES_PARERR;
    while (count--) {
        memcpy(bounce, buffer, 512);
        if (sdio_write_block((uint32_t)sector++, bounce)) return RES_ERROR;
        buffer += 512;
    }
    return RES_OK;
}
DRESULT disk_ioctl(BYTE drive, BYTE cmd, void *buffer) {
    if (drive || !disk_ready) return RES_NOTRDY;
    if (cmd == CTRL_SYNC) return RES_OK; /* All SD transfers are synchronous. */
    if (!buffer) return RES_PARERR;
    if (cmd == GET_SECTOR_SIZE) { *(WORD *)buffer = 512; return RES_OK; }
    if (cmd == GET_BLOCK_SIZE) { *(DWORD *)buffer = 1; return RES_OK; }
    return RES_PARERR; /* Formatting/partitioning are deliberately not built. */
}

static const char *mode_name(unsigned mode) {
    return mode == 0 ? "fast" : mode == SDIO_MODE_SLOW ? "slow" : "slow 1-bit";
}
/* Say what the card holds, so a failed mount can be read off the screen:
 * sector 0 signature, the first partition's type and start, and the first
 * bytes of the volume boot record found there. */
static void describe_card(unsigned mode) {
    uint8_t type = 0; uint32_t start = 0;
    char vbr[9] = "?";
    int n;
    if (sdio_read_block(0, bounce)) {
        n = snprintf(diag_text, sizeof(diag_text), "stage %u, OCR %08x, %s, sector 0 unreadable",
            sdio_diag.stage, sdio_diag.ocr, mode_name(mode));
        (void)n; return;
    }
    {
        int sig = bounce[510] == 0x55 && bounce[511] == 0xaa;
        type = bounce[450];
        start = bounce[454] | bounce[455] << 8 | bounce[456] << 16 | (uint32_t)bounce[457] << 24;
        memcpy(vbr, bounce + 3, 8); vbr[8] = 0;
        n = snprintf(diag_text, sizeof(diag_text), "OCR %08x %s%s, %s; sector 0 %s, part type %02x at %u, oem '%s'",
            sdio_diag.ocr, sdio_diag.flags & SDIO_MODE_4BIT_ON ? "4-bit" : "1-bit",
            sdio_diag.flags & SDIO_MODE_HS_ON ? " HS" : "", mode_name(mode),
            sig ? "55aa" : "no sig", type, (unsigned)start, vbr);
    }
    if (type && type != 0xee && start && (size_t)n < sizeof(diag_text) && !sdio_read_block(start, bounce)) {
        memcpy(vbr, bounce + 3, 8); vbr[8] = 0;
        snprintf(diag_text + n, sizeof(diag_text) - n, "; vbr %s '%s'",
            bounce[510] == 0x55 && bounce[511] == 0xaa ? "55aa" : "no sig", vbr);
    }
}
int wos_storage_init(void) {
    /* Try the fast card setup first; if the card answers but its data does
     * not make sense, set it up again slower and then on one data line. */
    static const unsigned modes[] = { 0, SDIO_MODE_SLOW, SDIO_MODE_SLOW | SDIO_MODE_1BIT };
    unsigned i;
    f_mount(NULL, "", 0);
    last_probe_ms = sys_timer_ms();
    mount_result = FR_NOT_READY;
    snprintf(diag_text, sizeof(diag_text), "no card answered");
    for (i = 0; i < sizeof(modes) / sizeof(*modes); i++) {
        disk_ready = 0;
        sdio_mode = modes[i];
        fprintf(stderr, "WeaverOS: probing microSD (%s)\n", mode_name(modes[i]));
        sdio_init();
        if (sdcard_init()) {
            snprintf(diag_text, sizeof(diag_text), "no card answered (stage %u, %s)", sdio_diag.stage, mode_name(modes[i]));
            fprintf(stderr, "WeaverOS: card unavailable\n");
            if (i == 0) continue; /* a bad high-speed switch can look like no card */
            break;
        }
        disk_ready = 1;
        describe_card(modes[i]);
        mount_result = f_mount(&volume, "", 1);
        fprintf(stderr, "WeaverOS: SD %s; mount result=%d fs=%u\n", diag_text, mount_result, volume.fs_type);
        if (mount_result == FR_OK || mount_result == FR_NOT_ENABLED) break;
        f_mount(NULL, "", 0);
    }
    return mount_result == FR_OK;
}
/* Card inserted after boot, or a failed first try: probe again when the
 * user opens the card, at most every 3 s. */
int wos_storage_retry(void) {
    if (mount_result == FR_OK) return 1;
    if (sys_timer_ms() - last_probe_ms < 3000) return 0;
    return wos_storage_init();
}
const char *wos_storage_diag(void) { return diag_text; }
int wos_storage_status(void) { return mount_result; }
uint32_t wos_storage_capacity_kb(void) {
    uint64_t size;
    if (mount_result != FR_OK) return 0;
    size = (uint64_t)(volume.n_fatent - 2) * volume.csize / 2;
    return size > UINT32_MAX ? UINT32_MAX : (uint32_t)size;
}

typedef void (*entry_fn)(void *, const char *, uint32_t, uint32_t);
int wos_storage_list(const char *path, entry_fn cb, void *data) {
    DIR dir; FILINFO entry;
    char resolved[PATH_CAPACITY];
    FRESULT result;
    unsigned count = 0;
    if (mount_result != FR_OK) return -mount_result;
    result = storage_path(resolved, path);
    if (result != FR_OK || !cb) return -(int)(result ? result : FR_INVALID_PARAMETER);
    result = f_opendir(&dir, resolved);
    if (result != FR_OK) return -(int)result;
    while (count < 4096 && (result = f_readdir(&dir, &entry)) == FR_OK && entry.fname[0]) {
        cb(data, entry.fname, !!(entry.fattrib & AM_DIR), entry.fsize > UINT32_MAX ? UINT32_MAX : (uint32_t)entry.fsize);
        count++;
    }
    f_closedir(&dir);
    fprintf(stderr, "WeaverOS: SD list %s: %u entries, result=%u\n", path, count, result);
    return result == FR_OK ? (int)count : -(int)result;
}
int wos_storage_read(const char *path, uint32_t offset, void *data, uint32_t len) {
    FIL file; UINT count = 0; FRESULT result;
    char resolved[PATH_CAPACITY];
    if (mount_result != FR_OK) return -mount_result;
    if (len > INT32_MAX || (!data && len)) return -FR_INVALID_PARAMETER;
    result = storage_path(resolved, path);
    if (result == FR_OK) result = f_open(&file, resolved, FA_READ);
    if (result != FR_OK) return -(int)result;
    if (offset) result = f_lseek(&file, offset);
    if (result == FR_OK) result = f_read(&file, data, len, &count);
    f_close(&file);
    return result == FR_OK ? (int)count : -(int)result;
}
int wos_storage_size(const char *path) {
    FILINFO entry;
    char resolved[PATH_CAPACITY];
    if (mount_result != FR_OK || storage_path(resolved, path) != FR_OK || f_stat(resolved, &entry) != FR_OK || (entry.fattrib & AM_DIR) || entry.fsize > INT32_MAX) return -1;
    return (int)entry.fsize;
}
int wos_storage_mkdir(const char *path) {
    char resolved[PATH_CAPACITY]; FRESULT result;
    if (mount_result != FR_OK) return FR_NOT_READY;
    result = storage_path(resolved, path);
    return result == FR_OK ? f_mkdir(resolved) : result;
}
int wos_storage_write(const char *path, const void *data, uint32_t len, int overwrite) {
    FIL file; UINT count; FRESULT result, close_result;
    char resolved[PATH_CAPACITY];
    if (mount_result != FR_OK) return FR_NOT_READY;
    if (!data && len) return FR_INVALID_PARAMETER;
    result = storage_path(resolved, path);
    if (result == FR_OK) result = f_open(&file, resolved, FA_WRITE | (overwrite ? FA_CREATE_ALWAYS : FA_CREATE_NEW));
    if (result != FR_OK) return result;
    result = f_write(&file, data, len, &count);
    close_result = f_close(&file);
    if (result != FR_OK) return result;
    if (count != len) return FR_DISK_ERR;
    return close_result;
}
static int child_path(char *out, size_t capacity, const char *parent, const char *name) {
    size_t a = strlen(parent), b = strlen(name);
    if (a + b + 2 > capacity) return 0;
    memcpy(out, parent, a);
    if (a && parent[a - 1] != '/') out[a++] = '/';
    memcpy(out + a, name, b + 1);
    return 1;
}
static FRESULT copy_tree(const char *from, const char *to, unsigned depth) {
    FILINFO info; FRESULT result;
    if (depth > 8 || !operation_budget) return FR_DENIED;
    operation_budget--;
    result = f_stat(from, &info);
    if (result != FR_OK) return result;
    if (!(info.fattrib & AM_DIR)) {
        FIL in, out; UINT count, written; FRESULT close_result;
        result = f_open(&in, from, FA_READ);
        if (result != FR_OK) return result;
        result = f_open(&out, to, FA_WRITE | FA_CREATE_NEW);
        if (result != FR_OK) { f_close(&in); return result; }
        do {
            result = f_read(&in, copy_buffer, sizeof(copy_buffer), &count);
            if (result != FR_OK || !count) break;
            result = f_write(&out, copy_buffer, count, &written);
            if (result == FR_OK && count != written) result = FR_DISK_ERR;
        } while (result == FR_OK);
        close_result = f_close(&out); f_close(&in);
        if (result == FR_OK) result = close_result;
        if (result != FR_OK) f_unlink(to); /* Do not leave a truncated file. */
        return result;
    } else {
        DIR dir; char source[1024], target[1024];
        result = f_mkdir(to);
        if (result != FR_OK) return result;
        result = f_opendir(&dir, from);
        if (result != FR_OK) return result;
        while ((result = f_readdir(&dir, &info)) == FR_OK && info.fname[0]) {
            if (!child_path(source, sizeof(source), from, info.fname) || !child_path(target, sizeof(target), to, info.fname)) { result = FR_INVALID_NAME; break; }
            result = copy_tree(source, target, depth + 1);
            if (result != FR_OK) break;
        }
        f_closedir(&dir);
        return result;
    }
}
int wos_storage_copy(const char *from, const char *to, int move_file) {
    FILINFO info; FRESULT result;
    char source[PATH_CAPACITY], target[PATH_CAPACITY];
    if (mount_result != FR_OK) return FR_NOT_READY;
    result = storage_path(source, from);
    if (result == FR_OK) result = storage_path(target, to);
    if (result != FR_OK) return result;
    if (!strcmp(source, "/") || !strcmp(target, "/")) return FR_DENIED;
    result = f_stat(source, &info);
    if (result != FR_OK) return result;
    if (info.fattrib & AM_DIR) {
        /* Compare on-disk directory identities, including case, Unicode and
         * short-name aliases: moving/copying into oneself corrupts a tree. */
        DIR dir; DWORD source_cluster; char *end;
        result = f_opendir(&dir, source);
        if (result != FR_OK) return result;
        source_cluster = dir.obj.sclust;
        f_closedir(&dir);
        end = strrchr(target, '/');
        while (end && end != target) {
            *end = 0;
            result = f_opendir(&dir, target);
            *end = '/';
            if (result != FR_OK) return result;
            if (source_cluster == dir.obj.sclust) { f_closedir(&dir); return FR_DENIED; }
            f_closedir(&dir);
            do { end--; } while (end != target && *end != '/');
        }
    }
    result = f_stat(target, &info);
    if (result == FR_OK) return FR_EXIST;
    if (result != FR_NO_FILE) return result;
    if (move_file) return f_rename(source, target); /* Updates FAT directory '..'. */
    operation_budget = 20000;
    return copy_tree(source, target, 0);
}
static FRESULT remove_tree(const char *path, unsigned depth) {
    FILINFO info; FRESULT result;
    if (depth > 8 || !operation_budget) return FR_DENIED;
    operation_budget--;
    result = f_stat(path, &info);
    if (result != FR_OK) return result;
    if (info.fattrib & AM_DIR) {
        DIR dir; char child[1024];
        result = f_opendir(&dir, path);
        if (result != FR_OK) return result;
        while ((result = f_readdir(&dir, &info)) == FR_OK && info.fname[0]) {
            if (!child_path(child, sizeof(child), path, info.fname)) { result = FR_INVALID_NAME; break; }
            result = remove_tree(child, depth + 1);
            if (result != FR_OK) break;
        }
        f_closedir(&dir);
        if (result != FR_OK) return result;
    }
    return f_unlink(path);
}
int wos_storage_remove(const char *path) {
    char resolved[PATH_CAPACITY]; FRESULT result;
    if (mount_result != FR_OK) return FR_NOT_READY;
    result = storage_path(resolved, path);
    if (result != FR_OK) return result;
    if (!strcmp(resolved, "/")) return FR_DENIED;
    operation_budget = 20000;
    return remove_tree(resolved, 0);
}
uint32_t wos_storage_free_kb(void) {
    FATFS *fs; DWORD clusters; uint64_t size;
    if (mount_result != FR_OK || f_getfree("", &clusters, &fs) != FR_OK) return 0;
    size = (uint64_t)clusters * fs->csize / 2;
    return size > UINT32_MAX ? UINT32_MAX : (uint32_t)size;
}
