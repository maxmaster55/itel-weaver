// SPDX-License-Identifier: GPL-2.0-only
/*
 * atc: send AT commands (and mocord's live '!' commands) to the modem.
 *
 *   atc 'AT+CREG?' 'AT+CSQ'          one command per argument
 *   atc -i                           interactive: type commands, Ctrl-D quits
 *   atc -t 30 'ATD+201234567;'       wait up to 30 s per answer (default 10)
 *   atc -q '!get:0x81C49948'         print only the answer lines, no echo
 *
 * Talks to mocord's AT server (127.0.0.1:4750, or $ATC_HOST / $ATC_PORT).
 * Each command waits for its final result (OK, ERROR, +CME ERROR, NO CARRIER,
 * BUSY, NO ANSWER, CONNECT), or a "! ..." line for a live command. Exit
 * status: 0 when the last command ended in OK (or a live command answered),
 * 1 on an error result, 2 when the modem is not reachable or timed out.
 * Unsolicited lines that arrive meanwhile are printed too.
 */
#include <arpa/inet.h>
#include <errno.h>
#include <netinet/in.h>
#include <poll.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <time.h>
#include <unistd.h>

static int fd = -1, quiet, timeout_s = 10;

static long now_ms(void)
{
	struct timespec t;

	clock_gettime(CLOCK_MONOTONIC, &t);
	return t.tv_sec * 1000L + t.tv_nsec / 1000000;
}

static int connect_modem(void)
{
	const char *h = getenv("ATC_HOST"), *p = getenv("ATC_PORT");
	struct sockaddr_in a = { .sin_family = AF_INET, .sin_port = htons(p ? atoi(p) : 4750) };

	a.sin_addr.s_addr = inet_addr(h ? h : "127.0.0.1");
	fd = socket(AF_INET, SOCK_STREAM, 0);
	if (fd < 0 || connect(fd, (struct sockaddr *)&a, sizeof(a))) {
		fprintf(stderr, "atc: modem not reachable: %s\n", strerror(errno));
		return -1;
	}
	return 0;
}

/* 0 OK, 1 error result, 2 timeout/closed */
static int run(const char *cmd)
{
	char buf[1024], line[512];
	size_t ln = 0;
	int live = cmd[0] == '!';
	long end = now_ms() + timeout_s * 1000L;

	if (!quiet)
		printf("> %s\n", cmd);
	if (dprintf(fd, "%s\r\n", cmd) < 0)
		return 2;
	for (;;) {
		struct pollfd pf = { fd, POLLIN, 0 };
		long left = end - now_ms();
		ssize_t k;

		if (left <= 0 || poll(&pf, 1, (int)left) <= 0) {
			fprintf(stderr, "atc: no answer to %s\n", cmd);
			return 2;
		}
		k = read(fd, buf, sizeof(buf));
		if (k <= 0)
			return 2;
		for (ssize_t i = 0; i < k; i++) {
			char c = buf[i];

			if (c == '\r')
				continue;
			if (c != '\n' && !(c == ' ' && ln == 1 && line[0] == '>')) {
				if (ln + 1 < sizeof(line))
					line[ln++] = c;
				continue;
			}
			if (c == ' ')	/* the SMS text prompt "> " */
				line[ln++] = c;
			line[ln] = 0;
			ln = 0;
			if (!line[0])
				continue;
			puts(line);
			fflush(stdout);
			if (live && line[0] == '!')
				return strstr(line, "bad command") ? 1 : 0;
			if (live)
				continue;
			if (!strcmp(line, "OK") || !strcmp(line, "> ") || !strncmp(line, "CONNECT", 7))
				return 0;
			if (strstr(line, "ERROR") || !strcmp(line, "NO CARRIER") || !strcmp(line, "BUSY") ||
			    !strcmp(line, "NO ANSWER") || !strcmp(line, "NO DIALTONE"))
				return 1;
		}
	}
}

int main(int argc, char **argv)
{
	int i = 1, r = 0, inter = 0;

	for (; i < argc && argv[i][0] == '-' && argv[i][1]; i++) {
		if (!strcmp(argv[i], "-q"))
			quiet = 1;
		else if (!strcmp(argv[i], "-i"))
			inter = 1;
		else if (!strcmp(argv[i], "-t") && i + 1 < argc)
			timeout_s = atoi(argv[++i]);
		else {
			fprintf(stderr, "usage: atc [-q] [-t SEC] [-i] COMMAND...\n");
			return 2;
		}
	}
	if (connect_modem())
		return 2;
	for (; i < argc; i++)
		r = run(argv[i]);
	if (inter) {
		char l[512];

		quiet = 1;
		while (fputs("at> ", stdout), fflush(stdout), fgets(l, sizeof(l), stdin)) {
			l[strcspn(l, "\r\n")] = 0;
			if (l[0])
				r = run(l);
		}
	}
	close(fd);
	return r;
}
