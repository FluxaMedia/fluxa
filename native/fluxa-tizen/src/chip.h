/* The "chip" picture path (chip.c), for video_path.c; all on its thread. */
#pragma once

/* `output`: the library's window data, `second`: on the second video plane,
 * `give_back`: its release function.
 * 1 if ready; then fluxa_chip_released must be its release callback. */
int fluxa_chip_open(char *output, int count, int second, int fps_x100, void (*give_back)(int));
void fluxa_chip_released(int buffer);
void fluxa_chip_free(void);
int fluxa_chip_show(int buffer, double period_ns);
int fluxa_chip_end(void);
void fluxa_chip_close(void);
uint32_t fluxa_window_picture(int card);
