/* Exercises the exact phone adapter and FatFs against file-backed SD sectors.
 * No filesystem calls in the adapter are replaced; only the SDIO hardware is. */
#define _POSIX_C_SOURCE 200809L
#include <assert.h>
#include <fcntl.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include "ff.h"
#include "diskio.h"

int wos_storage_init(void);
int wos_storage_status(void);
uint32_t wos_storage_capacity_kb(void);
int wos_storage_list(const char *, void (*)(void *, const char *, uint32_t, uint32_t), void *);
int wos_storage_read(const char *, uint32_t, void *, uint32_t);
int wos_storage_size(const char *);
int wos_storage_mkdir(const char *);
int wos_storage_write(const char *, const void *, uint32_t, int);
int wos_storage_copy(const char *, const char *, int);
int wos_storage_remove(const char *);
static int card_fd, card_missing, fail_read, fail_write;
static off_t card_size;
#include "sdio.h"
unsigned sdio_mode;
sdio_diag_t sdio_diag;
uint32_t sys_timer_ms(void) { return 0; }
void sdio_init(void) {}
int sdcard_init(void) { return card_missing; }
int sdio_read_block(uint32_t index, uint8_t *buffer) {
    if (fail_read) { fail_read = 0; return -1; }
    off_t offset = (off_t)index * 512;
    if (offset + 512 > card_size) return -1;
    return pread(card_fd, buffer, 512, offset) == 512 ? 0 : -1;
}
int sdio_write_block(uint32_t index, uint8_t *buffer) {
    if (fail_write) { fail_write = 0; return -1; }
    off_t offset = (off_t)index * 512;
    if (offset + 512 > card_size) return -1;
    return pwrite(card_fd, buffer, 512, offset) == 512 ? 0 : -1;
}
uint32_t wos_fat_time(void) { return (46u << 25) | (11u << 21) | (6u << 16) | (12u << 11); }
static unsigned listed, found_long;
static char long_name[400];
static void entry(void *unused, const char *name, uint32_t directory, uint32_t size) {
    (void)unused; (void)directory; (void)size;
    listed++;
    if (!strcmp(name, long_name)) found_long++;
}
static void check_data(const char *path, const unsigned char *expected, unsigned size) {
    unsigned char actual[20000];
    assert(wos_storage_size(path) == (int)size);
    assert(wos_storage_read(path, 0, actual, sizeof actual) == (int)size);
    assert(!memcmp(expected, actual, size));
    assert(wos_storage_read(path, size + 32, actual, 16) == 0);
    if (size > 256) {
        assert(wos_storage_read(path, 123, actual, 137) == 137);
        assert(!memcmp(expected + 123, actual, 137));
    }
}
int main(int argc, char **argv) {
    unsigned char payload[19000], sector[512];
    char path[1024], target[1024];
    DIR dir, parent;
    assert(argc == 3);
    card_fd = open(argv[1], O_RDWR); assert(card_fd >= 0);
    card_size = lseek(card_fd, 0, SEEK_END); assert(card_size > 0);
    card_missing = 1;
    assert(!wos_storage_init() && wos_storage_status() == FR_NOT_READY);
    assert(wos_storage_write("/test", "", 0, 0) == FR_NOT_READY);
    card_missing = 0;
    assert(wos_storage_init());
    assert(wos_storage_capacity_kb() > 10000);
    assert(f_opendir(&dir, "/") == FR_OK);
    assert(dir.obj.fs->fs_type == atoi(argv[2]));
    assert(f_closedir(&dir) == FR_OK);
    assert(wos_storage_remove("/") == FR_DENIED);
    assert(wos_storage_remove("////") == FR_DENIED);
    assert(wos_storage_mkdir("/../evil") == FR_INVALID_NAME);
    assert(wos_storage_mkdir("/0:evil") == FR_INVALID_NAME);
    assert(wos_storage_mkdir("/test.") == FR_INVALID_NAME);
    assert(wos_storage_write("relative", "", 0, 0) == FR_INVALID_NAME);
    for (unsigned i = 0; i < sizeof payload; i++) payload[i] = (unsigned char)(i * 71 + i / 255);
    assert(wos_storage_mkdir("/Source folder") == FR_OK);
    assert(wos_storage_mkdir("/Source folder/Child") == FR_OK);
    assert(wos_storage_mkdir("/Target folder") == FR_OK);
    assert(wos_storage_write("/Source folder/Child/music.bin", payload, sizeof payload, 0) == FR_OK);
    assert(wos_storage_write("/Source folder/Child/music.bin", "bad", 3, 0) == FR_EXIST);
    check_data("/Source folder/Child/music.bin", payload, sizeof payload);
    for (unsigned i = 0; i < 160; i++) { long_name[2 * i] = '\xd8'; long_name[2 * i + 1] = '\xa7'; }
    strcpy(long_name + 320, ".txt");
    snprintf(path, sizeof path, "/Source folder/%s", long_name);
    assert(wos_storage_write(path, "unicode", 7, 0) == FR_OK);
    assert(wos_storage_list("/Source folder", entry, NULL) == 2);
    assert(listed == 2 && found_long == 1);
    assert(wos_storage_copy("/Source folder", "/SOURCE FOLDER/Child/inside", 0) == FR_DENIED);
    assert(wos_storage_copy("/Source folder", "/SOURCE FOLDER/Child/inside", 1) == FR_DENIED);
    assert(wos_storage_copy("/Source folder/", "//Source folder//Child/inside", 1) == FR_DENIED);
    FILINFO info;
    assert(f_stat("/Source folder", &info) == FR_OK);
    if (info.altname[0]) {
        snprintf(target, sizeof target, "/%s/Child/alias", info.altname);
        assert(wos_storage_copy("/Source folder", target, 1) == FR_DENIED);
    }
    assert(wos_storage_mkdir("/\xc3\x84pfel") == FR_OK);
    assert(wos_storage_mkdir("/\xc3\x84pfel/child") == FR_OK);
    assert(wos_storage_copy("/\xc3\x84pfel", "/\xc3\xa4PFEL/child/self", 1) == FR_DENIED);
    assert(wos_storage_remove("/\xc3\x84pfel") == FR_OK);
    assert(wos_storage_copy("/Source folder", "/Source folder", 0) == FR_EXIST);
    assert(wos_storage_copy("/Source folder", "/Copied folder", 0) == FR_OK);
    check_data("/Copied folder/Child/music.bin", payload, sizeof payload);
    assert(wos_storage_copy("/Copied folder/Child", "/Target folder/Moved child", 1) == FR_OK);
    assert(wos_storage_size("/Copied folder/Child/music.bin") == -1);
    check_data("/Target folder/Moved child/music.bin", payload, sizeof payload);
    assert(f_opendir(&dir, "/Target folder/Moved child") == FR_OK);
    assert(f_opendir(&parent, "/Target folder") == FR_OK);
    if (dir.obj.fs->fs_type != FS_EXFAT) {
        LBA_t lba = dir.obj.fs->database + (dir.obj.sclust - 2) * dir.obj.fs->csize;
        assert(disk_read(0, sector, lba, 1) == RES_OK);
        assert(sector[32] == '.' && sector[33] == '.');
        uint32_t cluster = sector[58] | sector[59] << 8 | sector[52] << 16 | sector[53] << 24;
        assert(cluster == parent.obj.sclust);
    }
    assert(f_closedir(&dir) == FR_OK && f_closedir(&parent) == FR_OK);
    assert(wos_storage_copy("/Target folder/Moved child/music.bin", "/Copied folder/copy.bin", 0) == FR_OK);
    assert(wos_storage_copy("/Copied folder/copy.bin", "/Target folder/Moved child/music.bin", 1) == FR_EXIST);
    check_data("/Target folder/Moved child/music.bin", payload, sizeof payload);
    assert(wos_storage_write("/Copied folder/copy.bin", "replacement", 11, 1) == FR_OK);
    check_data("/Copied folder/copy.bin", (const unsigned char *)"replacement", 11);
    assert(wos_storage_write("/Copied folder/empty", NULL, 0, 0) == FR_OK);
    assert(wos_storage_size("/Copied folder/empty") == 0);
    assert(wos_storage_mkdir("/deep") == FR_OK);
    strcpy(path, "/deep");
    for (unsigned i = 0; i < 7; i++) { strcat(path, "/d"); assert(wos_storage_mkdir(path) == FR_OK); }
    strcat(path, "/data");
    assert(wos_storage_write(path, payload, sizeof payload, 0) == FR_OK);
    assert(wos_storage_copy("/deep", "/deep-copy", 0) == FR_OK);
    assert(strlen(path) + 6 < sizeof target);
    strcpy(target, "/deep-copy");
    strcat(target, path + strlen("/deep"));
    check_data(target, payload, sizeof payload);
    assert(wos_storage_remove("/deep-copy") == FR_OK);
    assert(wos_storage_remove("/deep") == FR_OK);
    assert(wos_storage_remove("/Copied folder") == FR_OK);
    assert(wos_storage_remove("/Source folder") == FR_OK);
    /* Force an uncached read failure and verify the error reaches the caller. */
    assert(wos_storage_init());
    fail_read = 1;
    assert(wos_storage_read("/Target folder/Moved child/music.bin", 0, payload, sizeof payload) < 0);
    assert(wos_storage_init());
    fail_write = 1;
    assert(wos_storage_write("/write-error", payload, sizeof payload, 0) == FR_DISK_ERR);
    assert(wos_storage_init());
    /* A failed create may have registered its name before the failed transfer. */
    int removed = wos_storage_remove("/write-error");
    assert(removed == FR_OK || removed == FR_NO_FILE);
    assert(wos_storage_remove("/Target folder") == FR_OK);
    assert(wos_storage_init()); /* Persisted directory/FAT metadata survives remount. */
    listed = 0;
    assert(wos_storage_list("/", entry, NULL) == 0 && listed == 0);
    assert(disk_read(1, sector, 0, 1) == RES_NOTRDY);
    assert(disk_read(0, sector, 0, 0) == RES_PARERR);
    assert(disk_read(0, sector, UINT32_MAX, 2) == RES_PARERR);
    assert(close(card_fd) == 0);
    printf("PASS native phone storage %s\n", argv[1]);
    return 0;
}
