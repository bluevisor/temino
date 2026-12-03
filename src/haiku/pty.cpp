/*
 * Temino's Haiku layer: a program on a pseudo-terminal, behind the same
 * small C ABI as shim.cpp.
 */

#include <OS.h>
#include <image.h>

#include <errno.h>
#include <fcntl.h>
#include <pthread.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/ioctl.h>
#include <sys/wait.h>
#include <termios.h>
#include <unistd.h>


extern "C" {


static void
initialize_termios(struct termios& tio)
{
	// The same line discipline Haiku's Terminal sets up.
	tio.c_line = 0;
	tio.c_iflag &= ~(INLCR | IGNCR | ISTRIP | IGNBRK | BRKINT);
	tio.c_iflag |= ICRNL;
	tio.c_oflag &= ~(OCRNL | ONLRET | NLDLY | CRDLY | TABDLY | BSDLY | VTDLY
		| FFDLY);
	tio.c_oflag |= ONLCR | OPOST;
	tio.c_cflag &= ~(CBAUD | CSIZE);
	tio.c_cflag |= B19200 | CS8 | CREAD | HUPCL;
	tio.c_lflag |= ISIG | ICANON | ECHO | ECHOE | ECHONL;
	tio.c_lflag &= ~(ECHOK | IEXTEN);
	tio.c_cc[VINTR] = 'C' & 0x1f;
	tio.c_cc[VQUIT] = '\\' & 0x1f;
	tio.c_cc[VERASE] = 0x7f;
	tio.c_cc[VKILL] = 'U' & 0x1f;
	tio.c_cc[VEOF] = 'D' & 0x1f;
	tio.c_cc[VEOL] = 0;
	tio.c_cc[VMIN] = 4;
	tio.c_cc[VTIME] = 0;
	tio.c_cc[VEOL2] = 0;
	tio.c_cc[VSWTCH] = 0;
	tio.c_cc[VSTART] = 'Q' & 0x1f;
	tio.c_cc[VSTOP] = 'S' & 0x1f;
	tio.c_cc[VSUSP] = 'Z' & 0x1f;
}


// Starts a program on a new pseudo-terminal without fork(). Haiku's fork()
// makes every private area copy-on-write, including the Venus blob
// mappings this process holds once Vulkan is up, which breaks the command
// ring (Venus aborts) and later hangs the kernel when the areas go away.
// So the shell is started with load_image() as `self --pty-exec <tty>
// <columns> <rows> <cwd> <program> [args]`, and that fresh team sets up
// the terminal (temino_pty_exec) before exec'ing the program.
// Returns the team id and stores the master fd, or returns an error code
// (negative on Haiku).
int32_t
temino_spawn(const char* self, const char* const* argv, int32_t argc,
	const char* const* envp, const char* cwd, int32_t columns, int32_t rows,
	int32_t* masterOut)
{
	int master = posix_openpt(O_RDWR | O_NOCTTY);
	if (master < 0)
		return errno;
	fcntl(master, F_SETFD, FD_CLOEXEC);
	const char* ttyName;
	if (grantpt(master) != 0 || unlockpt(master) != 0
		|| (ttyName = ptsname(master)) == NULL) {
		int error = errno;
		close(master);
		return error;
	}

	char columnsText[16];
	char rowsText[16];
	snprintf(columnsText, sizeof(columnsText), "%d", (int)columns);
	snprintf(rowsText, sizeof(rowsText), "%d", (int)rows);
	const char* args[argc + 7];
	int count = 0;
	args[count++] = self;
	args[count++] = "--pty-exec";
	args[count++] = ttyName;
	args[count++] = columnsText;
	args[count++] = rowsText;
	args[count++] = cwd != NULL ? cwd : "";
	for (int32_t i = 0; i < argc; i++)
		args[count++] = argv[i];
	args[count] = NULL;

	thread_id team = load_image(count, args, (const char**)envp);
	if (team < 0) {
		close(master);
		return team;
	}
	resume_thread(team);
	*masterOut = master;
	return team;
}


// The child side of temino_spawn: argv is <tty> <columns> <rows> <cwd>
// <program> [args]. Only returns if something failed.
int32_t
temino_pty_exec(int32_t argc, const char* const* argv)
{
	if (argc < 5)
		return 2;
	const char* tty = argv[0];
	int columns = atoi(argv[1]);
	int rows = atoi(argv[2]);
	const char* cwd = argv[3];

	// A new session; the first tty it opens becomes its controlling tty.
	if (setsid() < 0)
		return 126;
	int slave = open(tty, O_RDWR);
	if (slave < 0)
		return 126;

	signal(SIGCHLD, SIG_DFL);
	signal(SIGHUP, SIG_DFL);
	signal(SIGQUIT, SIG_DFL);
	signal(SIGTERM, SIG_DFL);
	signal(SIGINT, SIG_DFL);
	signal(SIGTTOU, SIG_DFL);
	signal(SIGPIPE, SIG_DFL);
	sigset_t none;
	sigemptyset(&none);
	pthread_sigmask(SIG_SETMASK, &none, NULL);

	struct termios tio;
	tcgetattr(slave, &tio);
	initialize_termios(tio);
	dup2(slave, 0);
	dup2(slave, 1);
	dup2(slave, 2);
	if (slave > 2)
		close(slave);
	tcsetattr(0, TCSANOW, &tio);

	struct winsize size = {};
	size.ws_row = rows;
	size.ws_col = columns;
	ioctl(0, TIOCSWINSZ, &size, sizeof(size));
	tcsetpgrp(0, getpgrp());

	if (cwd[0] != '\0')
		chdir(cwd);
	execv(argv[4], (char* const*)(argv + 4));
	return 127;
}


int32_t
temino_pty_resize(int32_t master, int32_t columns, int32_t rows,
	int32_t pixelWidth, int32_t pixelHeight)
{
	struct winsize size = {};
	size.ws_row = rows;
	size.ws_col = columns;
	size.ws_xpixel = pixelWidth;
	size.ws_ypixel = pixelHeight;
	return ioctl(master, TIOCSWINSZ, &size, sizeof(size)) == 0 ? 0 : errno;
}


// Blocks until the child exits; returns its exit code (128 + signal when
// it was killed).
int32_t
temino_wait(int32_t pid)
{
	int status;
	while (waitpid(pid, &status, 0) < 0) {
		if (errno != EINTR)
			return -1;
	}
	if (WIFEXITED(status))
		return WEXITSTATUS(status);
	if (WIFSIGNALED(status))
		return 128 + WTERMSIG(status);
	return -1;
}


void
temino_hangup(int32_t pid)
{
	kill(-pid, SIGHUP);
	kill(pid, SIGHUP);
}


}
