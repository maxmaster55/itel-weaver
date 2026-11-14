/* Modem client for wtui: AT over TCP 127.0.0.1:4750 (mocord), or a fake
 * backend with canned replies for host testing (modem_use_fake()). */
#ifndef WTUI_MODEM_H
#define WTUI_MODEM_H
#include <stddef.h>

struct mstatus {
	int up;			/* socket connected */
	int csq;		/* 0..31, 99 or -1 unknown */
	char oper[24];		/* "" unknown */
	int act;		/* COPS access tech, -1 unknown */
	int creg, cgreg;	/* 0..5, -1 unknown */
	int cgatt;		/* 0/1, -1 unknown */
	int sim;		/* 1 READY, 0 not ready, -1 unknown */
	char apn[32];
};
struct mcall { int idx, dir, stat; char num[24]; };	/* stat: 0 act 1 held 2 dial 3 alert 4 incoming 5 waiting */
struct msms { int idx, mine; char num[24]; char date[24]; char text[161]; };

void modem_use_fake(void);
int modem_connect(void);	/* 1 if connected */
int modem_up(void);
int modem_fd(void);		/* pollable fd or -1 */
int modem_pump(void);		/* read unsolicited lines; returns 1 if something happened */
const char *modem_err(void);	/* last failure text */
int modem_raw(const char *cmd, char *out, size_t n, int ms);	/* 0 = OK */
int modem_status(struct mstatus *s);
int modem_calls(struct mcall *c, int max);	/* count, -1 on error */
int modem_dial(const char *num);
int modem_answer(void);
int modem_hangup(void);
int modem_sms_list(struct msms *m, int max);	/* count, -1 on error */
int modem_sms_send(const char *num, const char *text);

/* backend operations */
struct modem_ops {
	int (*open)(void);
	int (*fd)(void);
	int (*pump)(void);
	int (*cmd)(const char *cmd, char *out, size_t n, int ms);
	int (*sms_send)(const char *num, const char *text);
};
extern const struct modem_ops fake_ops;
void modem_set_err(const char *e);
#endif
