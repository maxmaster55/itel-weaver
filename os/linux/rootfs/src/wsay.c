// SPDX-License-Identifier: GPL-3.0-or-later
/*
 * wsay: text to speech for phone calls (docs/calls-and-sms.md). eSpeak NG (linked in
 * statically, data on the card) speaks the text; the samples are resampled
 * from eSpeak's 22050 Hz to 8 kHz mono S16LE (the GSM voice band), peak
 * normalised, and written to a raw file that mocord's `!say` plays into the
 * call.
 *
 *   wsay [-d DATADIR] [-v VOICE] [-s WPM] [-o OUT.pcm] TEXT...
 *   echo TEXT | wsay -o OUT.pcm
 *
 * DATADIR holds espeak-ng-data/ (default /sdcard/.weaveros/tts); VOICE
 * default "en-us"; OUT default /tmp/say.pcm. Prints the length in ms.
 * Build: scripts/build-wsay.sh.
 */
#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include <espeak-ng/speak_lib.h>

static short *in;
static size_t n_in, cap_in;

static int got(short *wav, int n, espeak_EVENT *ev)
{
	(void)ev;
	if (!wav)
		return 0;
	if (n_in + n > cap_in) {
		cap_in = (n_in + n) * 2 + 22050;
		in = realloc(in, cap_in * sizeof(*in));
		if (!in)
			return 1;
	}
	memcpy(in + n_in, wav, n * sizeof(*in));
	n_in += n;
	return 0;
}

int main(int argc, char **argv)
{
	const char *data = "/sdcard/.weaveros/tts", *voice = "en-us", *out = "/tmp/say.pcm";
	int wpm = 150, c, rate;
	char *text = NULL;
	size_t tl = 0;

	while ((c = getopt(argc, argv, "d:v:s:o:")) != -1) {
		switch (c) {
		case 'd': data = optarg; break;
		case 'v': voice = optarg; break;
		case 's': wpm = atoi(optarg); break;
		case 'o': out = optarg; break;
		default:
			fprintf(stderr, "usage: wsay [-d DATADIR] [-v VOICE] [-s WPM] [-o OUT.pcm] TEXT...\n");
			return 2;
		}
	}
	for (int i = optind; i < argc; i++) {
		size_t l = strlen(argv[i]);

		text = realloc(text, tl + l + 2);
		memcpy(text + tl, argv[i], l);
		tl += l;
		text[tl++] = ' ';
		text[tl] = 0;
	}
	if (!text) {	/* from stdin */
		size_t cap = 0, k;

		do {
			if (tl + 512 > cap)
				text = realloc(text, cap = cap * 2 + 1024);
			k = fread(text + tl, 1, cap - tl - 1, stdin);
			tl += k;
		} while (k > 0);
		text[tl] = 0;
	}
	if (!text || !*text) {
		fprintf(stderr, "wsay: no text\n");
		return 2;
	}
	rate = espeak_Initialize(AUDIO_OUTPUT_SYNCHRONOUS, 500, data, 0);
	if (rate <= 0) {
		fprintf(stderr, "wsay: no eSpeak data in %s/espeak-ng-data\n", data);
		return 1;
	}
	if (espeak_SetVoiceByName(voice) != EE_OK)
		fprintf(stderr, "wsay: voice %s not found, using the default\n", voice);
	espeak_SetParameter(espeakRATE, wpm, 0);
	espeak_SetSynthCallback(got);
	espeak_Synth(text, tl + 1, 0, POS_CHARACTER, 0, espeakCHARS_UTF8, NULL, NULL);
	espeak_Synchronize();
	espeak_Terminate();

	/* windowed sinc (Hann, 24 taps a side), cut-off 3.4 kHz, to 8 kHz */
	{
		const int half = 24;
		const double fc = 3400.0 / rate, step = (double)rate / 8000;
		size_t n_out = (size_t)(n_in / step);
		float *y = malloc((n_out + 1) * sizeof(*y));
		short *pcm = malloc((n_out + 1) * sizeof(*pcm));
		float peak = 1;
		FILE *f;

		if (!y || !pcm)
			return 1;
		for (size_t i = 0; i < n_out; i++) {
			double t = i * step, acc = 0;
			long c0 = (long)t;

			for (long k = c0 - half + 1; k <= c0 + half; k++) {
				double d = t - k, s;

				if (k < 0 || (size_t)k >= n_in)
					continue;
				s = d == 0 ? 2 * fc : sin(2 * M_PI * fc * d) / (M_PI * d);
				acc += in[k] * s * (0.5 + 0.5 * cos(M_PI * d / half));
			}
			y[i] = acc;
			if (fabsf(y[i]) > peak)
				peak = fabsf(y[i]);
		}
		for (size_t i = 0; i < n_out; i++)
			pcm[i] = (short)lrintf(y[i] * (0.707f * 32767 / peak));
		f = fopen(out, "wb");
		if (!f || fwrite(pcm, 2, n_out, f) != n_out || fclose(f)) {
			perror(out);
			return 1;
		}
		printf("%zu\n", n_out / 8);	/* milliseconds */
	}
	return 0;
}
