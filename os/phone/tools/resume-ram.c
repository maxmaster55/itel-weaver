/* Restart an interrupted RAM transfer in an already-connected stock FDL1.
 * Uses the pinned upstream framing/checksum implementation. This entry
 * point exposes only loading a DHTB RAM image at 0x80100000, never any
 * partition read/write/erase command. */
#define main unused_upstream_main
#include "spd_dump.c"
#undef main

int main(int argc, char **argv) {
    FILE *file;
    long size;
    uint8_t header[4], drain[512];
    libusb_device_handle *device;
    spdio_t *io;
    int actual, i;
    if (argc != 2) { fprintf(stderr, "usage: resume-ram IMAGE.bin\n"); return 2; }
    file = fopen(argv[1], "rb");
    if (!file) return 2;
    if (fread(header, 1, sizeof(header), file) != sizeof(header) || memcmp(header, "DHTB", 4)) {
        fclose(file); fprintf(stderr, "expected a DHTB RAM image\n"); return 2;
    }
    if (fseek(file, 0, SEEK_END)) { fclose(file); return 2; }
    size = ftell(file); fclose(file);
    if (size < 512 || size > 0x300000) { fprintf(stderr, "RAM image size is invalid\n"); return 2; }
    if (libusb_init(NULL)) return 1;
    device = libusb_open_device_with_vid_pid(NULL, 0x1782, 0x4d00);
    if (!device) { libusb_exit(NULL); return 1; }
    io = spdio_init(device, 0);
    io->flags |= FLAGS_TRANSCODE; /* FDL1 uses sum, not ROM CRC16. */
    io->verbose = 1;
    for (i = 0; i < 16; i++) {
        if (libusb_bulk_transfer(device, io->endp_in, drain, sizeof(drain), &actual, 50)) break;
    }
    fprintf(stderr, "Restarting RAM-only transfer (%ld bytes) at 0x80100000\n", size);
    send_file(io, argv[1], 0x80100000, 1, 528, 0, 0);
    encode_msg(io, BSL_CMD_EXEC_DATA, NULL, 0);
    send_msg(io);
    if (!recv_msg_timeout(io, 15000) || recv_type(io) != BSL_REP_ACK) ERR_EXIT("RAM execute was not acknowledged\n");
    spdio_free(io);
    libusb_exit(NULL);
    return 0;
}
