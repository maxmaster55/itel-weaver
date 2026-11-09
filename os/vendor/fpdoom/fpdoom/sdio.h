#ifndef SDIO_H
#define SDIO_H

#ifndef SDIO_VERBOSE
#define SDIO_VERBOSE 1
#endif

extern unsigned sdio_shl;

/* WeaverOS (ums9117 driver only): retry modes for sdcard_init and what
 * the last init saw, shown on screen when a card will not mount. */
enum {
	SDIO_MODE_SLOW = 1,     /* no high speed, 12 MHz */
	SDIO_MODE_1BIT = 2,     /* stay on the 1-bit bus */
	SDIO_MODE_4BIT_ON = 0x100, /* diag flags: 4-bit bus in use */
	SDIO_MODE_HS_ON = 0x200,   /* diag flags: high speed in use */
};
typedef struct { unsigned stage, ocr, flags; } sdio_diag_t;
extern unsigned sdio_mode;
extern sdio_diag_t sdio_diag;

void sdio_init(void);
int sdcard_init(void);
int sdio_read_block(uint32_t idx, uint8_t *buf);
int sdio_write_block(uint32_t idx, uint8_t *buf);

#if SDIO_VERBOSE > 1
extern int sdio_verbose;
#define SDIO_VERBOSITY(level) (sdio_verbose = (level))
#else
#define SDIO_VERBOSITY(level) (void)0
#endif

#endif
