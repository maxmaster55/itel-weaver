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
static uint8_t bounce[512] __attribute__((aligned(32)));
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

int wos_storage_init(void) {
    uint8_t mbr[512] __attribute__((aligned(32)));
    f_mount(NULL, "", 0);
    disk_ready = 0;
    mount_result = FR_NOT_READY;
    fprintf(stderr, "WeaverOS: probing microSD\n");
    sdio_init();
    if (sdcard_init()) { fprintf(stderr, "WeaverOS: card unavailable\n"); return 0; }
    disk_ready = 1;
    if (!sdio_read_block(0, mbr))
        fprintf(stderr, "WeaverOS: SD sector0 sig=%02x%02x partition=%02x OEM=%.8s\n", mbr[511], mbr[510], mbr[450], mbr + 3);
    mount_result = f_mount(&volume, "", 1);
    fprintf(stderr, "WeaverOS: mount result=%d fs=%u cluster=%u sectors\n", mount_result, volume.fs_type, volume.csize);
    return mount_result == FR_OK;
}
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
