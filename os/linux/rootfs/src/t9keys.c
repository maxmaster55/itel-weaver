/* t9keys: phone-keypad typing for the Linux console on the itel IT9220.
 *
 *   t9keys /dev/input/event0 /dev/tty1
 *
 * Grabs the keypad (so the kernel's own keyboard map stays out of it) and
 * types into the console with TIOCSTI, phone style:
 *   2..9, 0, 1   multi-tap letters (tap again within 1 s for the next one;
 *                hold for the digit)
 *   *            multi-tap symbols
 *   #            mode: abc -> ABC -> 123
 *   OK Enter, left soft Backspace, right soft Space, green Tab,
 *   red Ctrl-C, arrows as arrows (up/down = shell history).
 * The mode shows in the top-right corner of the screen (drawn straight into
 * /dev/fb0, redrawn twice a second).
 */
#include <errno.h>
#include <fcntl.h>
#include <linux/fb.h>
#include <linux/input.h>
#include <poll.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <sys/ioctl.h>
#include <sys/mman.h>
#include <time.h>
#include <unistd.h>

#define TAP_MS 1000

enum { M_LOWER, M_UPPER, M_DIGIT, M_COUNT };
static int mode = M_LOWER;
static int tty = -1;

static const char *const letters[10] = {
	"0+", ".,-/_:=~1", "abc2", "def3", "ghi4", "jkl5", "mno6", "pqrs7", "tuv8", "wxyz9",
};
static const char symbols[] = "*|>&;$\"'()<!?#%+@\\[]{}^`,";

static long now_ms(void)
{
	struct timespec ts;
	clock_gettime(CLOCK_MONOTONIC, &ts);
	return ts.tv_sec * 1000L + ts.tv_nsec / 1000000L;
}

static void type(const char *s, size_t n)
{
	for (size_t i = 0; i < n; i++)
		if (ioctl(tty, TIOCSTI, &s[i]) < 0)
			perror("t9keys: TIOCSTI");
}

static void type_c(char c) { type(&c, 1); }

/* ---- mode badge in the corner of the framebuffer ------------------------ */

static uint16_t *fb;
static unsigned fb_w, fb_h, fb_stride;

static uint8_t font_bits(char ch, int row)
{
	static const char *const pat[] = {
		/* letter, then 5 rows of 3 pixels ('#' = on) */
		"a", " ##" "  #" " ##" "# #" " ##",
		"b", "#  " "## " "# #" "# #" "## ",
		"c", "   " " ##" "#  " "#  " " ##",
		"A", " # " "# #" "###" "# #" "# #",
		"B", "## " "# #" "## " "# #" "## ",
		"C", " ##" "#  " "#  " "#  " " ##",
		"1", " # " "## " " # " " # " "###",
		"2", "## " "  #" " # " "#  " "###",
		"3", "## " "  #" " # " "  #" "## ",
	};
	for (unsigned i = 0; i < sizeof pat / sizeof pat[0]; i += 2) {
		if (pat[i][0] != ch)
			continue;
		const char *r = pat[i + 1] + row * 3;
		return (uint8_t)((r[0] == '#') << 2 | (r[1] == '#') << 1 | (r[2] == '#'));
	}
	return 0;
}

static void draw_badge(void)
{
	static const char *const label[M_COUNT] = { "abc", "ABC", "123" };
	const int scale = 2, w = 3 * 4 * scale + scale, h = 7 * scale;
	const char *s = label[mode];

	if (!fb)
		return;
	int x0 = (int)fb_w - w - 1, y0 = 1;
	for (int y = 0; y < h; y++)
		for (int x = 0; x < w; x++)
			fb[(y0 + y) * fb_stride + x0 + x] = 0x2945;	/* dark blue-grey */
	for (int c = 0; c < 3; c++)
		for (int row = 0; row < 5; row++) {
			uint8_t bits = font_bits(s[c], row);
			for (int col = 0; col < 3; col++) {
				if (!(bits & (4 >> col)))
					continue;
				for (int dy = 0; dy < scale; dy++)
					for (int dx = 0; dx < scale; dx++) {
						int x = x0 + scale + (c * 4 + col) * scale + dx;
						int y = y0 + scale + row * scale + dy;
						fb[y * fb_stride + x] = 0xffe0;	/* yellow */
					}
			}
		}
}

static void open_fb(void)
{
	struct fb_var_screeninfo v;
	struct fb_fix_screeninfo f;
	int fd = open("/dev/fb0", O_RDWR);

	if (fd < 0)
		return;
	if (ioctl(fd, FBIOGET_VSCREENINFO, &v) == 0 && ioctl(fd, FBIOGET_FSCREENINFO, &f) == 0 &&
	    v.bits_per_pixel == 16) {
		void *p = mmap(NULL, f.smem_len, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
		if (p != MAP_FAILED) {
			fb = p;
			fb_w = v.xres;
			fb_h = v.yres;
			fb_stride = f.line_length / 2;
		}
	}
	close(fd);
}

/* ---- keys --------------------------------------------------------------- */

static int digit_of(int code)
{
	switch (code) {
	case KEY_0: return 0;
	case KEY_1: return 1;
	case KEY_2: return 2;
	case KEY_3: return 3;
	case KEY_4: return 4;
	case KEY_5: return 5;
	case KEY_6: return 6;
	case KEY_7: return 7;
	case KEY_8: return 8;
	case KEY_9: return 9;
	}
	return -1;
}

static int last_code = -1, tap_idx;
static long last_ms;
static int held_done;

static void multitap(int code, const char *set)
{
	long t = now_ms();
	size_t n = strlen(set);

	if (code == last_code && t - last_ms < TAP_MS && n > 1) {
		tap_idx = (tap_idx + 1) % (int)n;
		type_c(0x7f);			/* replace the last letter */
	} else {
		tap_idx = 0;
	}
	char c = set[tap_idx];
	if (mode == M_UPPER && c >= 'a' && c <= 'z')
		c = (char)(c - 'a' + 'A');
	type_c(c);
	last_code = code;
	last_ms = t;
}

static void key(int code, int value)
{
	int d = digit_of(code);

	if (value == 2) {		/* auto-repeat (= held) */
		if (d >= 0 && mode != M_DIGIT && !held_done && code == last_code) {
			type_c(0x7f);	/* held digit: the digit itself */
			type_c((char)('0' + d));
			held_done = 1;
			last_code = -1;
		} else if (code == KEY_BACKSPACE) {
			type_c(0x7f);
		} else if (code == KEY_UP || code == KEY_DOWN || code == KEY_LEFT || code == KEY_RIGHT) {
			key(code, 1);
		}
		return;
	}
	if (value != 1)
		return;
	held_done = 0;

	if (d >= 0) {
		if (mode == M_DIGIT) {
			type_c((char)('0' + d));
			last_code = -1;
		} else {
			multitap(code, letters[d]);
		}
		return;
	}
	if (code != KEY_KPASTERISK)
		last_code = -1;
	switch (code) {
	case KEY_KPASTERISK:
		if (mode == M_DIGIT) type_c('*');
		else multitap(code, symbols);
		break;
	case KEY_NUMERIC_POUND:
		mode = (mode + 1) % M_COUNT;
		draw_badge();
		break;
	case KEY_ENTER: type_c('\r'); break;
	case KEY_BACKSPACE: type_c(0x7f); break;
	case KEY_SPACE: type_c(' '); break;
	case KEY_TAB: type_c('\t'); break;
	case KEY_ESC: type_c(0x03); break;		/* red key: Ctrl-C */
	case KEY_UP: type("\033[A", 3); break;
	case KEY_DOWN: type("\033[B", 3); break;
	case KEY_RIGHT: type("\033[C", 3); break;
	case KEY_LEFT: type("\033[D", 3); break;
	}
}

int main(int argc, char **argv)
{
	const char *dev = argc > 1 ? argv[1] : "/dev/input/event0";
	const char *ttyname = argc > 2 ? argv[2] : "/dev/tty1";
	int fd = -1;

	for (int i = 0; i < 50 && fd < 0; i++) {	/* devtmpfs may lag a little */
		fd = open(dev, O_RDONLY);
		if (fd < 0)
			usleep(100000);
	}
	if (fd < 0) {
		perror(dev);
		return 1;
	}
	tty = open(ttyname, O_RDWR | O_NOCTTY);
	if (tty < 0) {
		perror(ttyname);
		return 1;
	}
	if (ioctl(fd, EVIOCGRAB, 1) < 0)
		perror("t9keys: EVIOCGRAB");
	{
		unsigned int rep[2] = { 600, 120 };	/* hold = 600 ms */
		ioctl(fd, EVIOCSREP, rep);
	}
	open_fb();

	for (;;) {
		struct pollfd p = { .fd = fd, .events = POLLIN };
		int r = poll(&p, 1, 500);

		draw_badge();
		if (r <= 0)
			continue;
		struct input_event ev[16];
		ssize_t n = read(fd, ev, sizeof ev);
		if (n < 0) {
			if (errno == EINTR)
				continue;
			perror("t9keys: read");
			return 1;
		}
		for (size_t i = 0; i < (size_t)n / sizeof ev[0]; i++)
			if (ev[i].type == EV_KEY)
				key(ev[i].code, ev[i].value);
	}
}
