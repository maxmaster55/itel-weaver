// SPDX-License-Identifier: GPL-2.0-only
/*
 * wrec: record from the phone's microphone PCM (ums9117-audio.c, docs/linux.md)
 * without alsa-utils, and print the level as it goes.
 *
 *   wrec [-r RATE] [-s SECONDS] [-d /dev/snd/pcmC0D0c] [FILE.wav]
 *
 * S16_LE mono, RATE 8000..48000 in 4000 Hz steps (default 16000), 50 ms
 * periods. Every 250 ms one line: time, peak and mean |sample| (0..32767).
 * Tap or speak at the microphone: the numbers must jump. No FILE: levels
 * only. Exit 2 = the device says EBUSY (a call has the microphone).
 */
#include <errno.h>
#include <fcntl.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/ioctl.h>
#include <unistd.h>
#include <sound/asound.h>

static void mask_one(struct snd_pcm_hw_params *p, int which, unsigned int bit)
{
	struct snd_mask *m = &p->masks[which - SNDRV_PCM_HW_PARAM_FIRST_MASK];

	memset(m, 0, sizeof(*m));
	m->bits[bit / 32] = 1u << (bit % 32);
}

static void exact(struct snd_pcm_hw_params *p, int which, unsigned int v)
{
	struct snd_interval *i = &p->intervals[which - SNDRV_PCM_HW_PARAM_FIRST_INTERVAL];

	i->min = i->max = v;
	i->integer = 1;
}

static void wav_header(uint8_t *h, unsigned int rate, uint32_t len)
{
	uint32_t v[] = { 36 + len, 16, 1 | 1 << 16, rate, rate * 2, 2 | 16 << 16, len };

	memcpy(h, "RIFF", 4);
	memcpy(h + 4, &v[0], 4);
	memcpy(h + 8, "WAVEfmt ", 8);
	memcpy(h + 16, &v[1], 4);
	memcpy(h + 20, &v[2], 4);
	memcpy(h + 24, &v[3], 4);
	memcpy(h + 28, &v[4], 4);
	memcpy(h + 32, &v[5], 4);
	memcpy(h + 36, "data", 4);
	memcpy(h + 40, &v[6], 4);
}

int main(int argc, char **argv)
{
	const char *dev = "/dev/snd/pcmC0D0c", *out = NULL;
	unsigned int rate = 16000, secs = 5, frames, n, i, peak = 0;
	unsigned long sum = 0, cnt = 0, total = 0;
	struct snd_pcm_hw_params p;
	uint8_t hdr[44];
	int16_t *buf;
	int fd, wfd = -1, c;

	while ((c = getopt(argc, argv, "r:s:d:")) != -1) {
		if (c == 'r')
			rate = strtoul(optarg, NULL, 0);
		else if (c == 's')
			secs = strtoul(optarg, NULL, 0);
		else if (c == 'd')
			dev = optarg;
		else {
			fprintf(stderr, "usage: wrec [-r RATE] [-s SECONDS] [-d DEV] [FILE.wav]\n");
			return 1;
		}
	}
	if (optind < argc)
		out = argv[optind];
	/* ~50 ms in whole 320-byte DMA blocks (160 frames) */
	frames = (rate / 20 + 159) / 160 * 160;

	fd = open(dev, O_RDONLY);
	if (fd < 0) {
		perror(dev);
		return 1;
	}
	memset(&p, 0, sizeof(p));
	for (i = 0; i <= SNDRV_PCM_HW_PARAM_LAST_MASK - SNDRV_PCM_HW_PARAM_FIRST_MASK; i++)
		memset(&p.masks[i], 0xff, sizeof(p.masks[i]));
	for (i = 0; i <= SNDRV_PCM_HW_PARAM_LAST_INTERVAL - SNDRV_PCM_HW_PARAM_FIRST_INTERVAL; i++)
		p.intervals[i].max = ~0u;
	p.rmask = ~0u;
	mask_one(&p, SNDRV_PCM_HW_PARAM_ACCESS, SNDRV_PCM_ACCESS_RW_INTERLEAVED);
	mask_one(&p, SNDRV_PCM_HW_PARAM_FORMAT, SNDRV_PCM_FORMAT_S16_LE);
	exact(&p, SNDRV_PCM_HW_PARAM_CHANNELS, 1);
	exact(&p, SNDRV_PCM_HW_PARAM_RATE, rate);
	exact(&p, SNDRV_PCM_HW_PARAM_PERIOD_SIZE, frames);
	exact(&p, SNDRV_PCM_HW_PARAM_PERIODS, 8);
	if (ioctl(fd, SNDRV_PCM_IOCTL_HW_PARAMS, &p) < 0) {
		perror("HW_PARAMS");
		return 1;
	}
	if (ioctl(fd, SNDRV_PCM_IOCTL_PREPARE) < 0) {
		int e = errno;

		perror("PREPARE");
		return e == EBUSY ? 2 : 1;
	}
	if (out) {
		wfd = open(out, O_WRONLY | O_CREAT | O_TRUNC, 0644);
		if (wfd < 0) {
			perror(out);
			return 1;
		}
		wav_header(hdr, rate, 0);
		if (write(wfd, hdr, 44) != 44)
			perror(out);
	}
	buf = malloc(frames * 2);
	if (!buf)
		return 1;
	printf("recording %u Hz, %u s, period %u frames%s%s\n", rate, secs, frames,
	       out ? " -> " : "", out ? out : "");
	while (total < (unsigned long)rate * secs) {
		ssize_t r = read(fd, buf, frames * 2);

		if (r < 0 && errno == EPIPE) {
			printf("overrun\n");
			ioctl(fd, SNDRV_PCM_IOCTL_PREPARE);
			continue;
		}
		if (r <= 0) {
			perror("read");
			break;
		}
		n = r / 2;
		for (i = 0; i < n; i++) {
			unsigned int v = buf[i] < 0 ? -buf[i] : buf[i];

			sum += v;
			if (v > peak)
				peak = v;
		}
		cnt += n;
		total += n;
		if (wfd >= 0 && write(wfd, buf, n * 2) != (ssize_t)(n * 2))
			perror(out);
		if (cnt >= rate / 4) {
			printf("%6.2f s  peak %5u  mean %5lu\n", (double)total / rate, peak, sum / cnt);
			fflush(stdout);
			peak = 0;
			sum = cnt = 0;
		}
	}
	if (wfd >= 0) {
		wav_header(hdr, rate, total * 2);
		if (pwrite(wfd, hdr, 44, 0) != 44)
			perror(out);
		close(wfd);
	}
	close(fd);
	return 0;
}
