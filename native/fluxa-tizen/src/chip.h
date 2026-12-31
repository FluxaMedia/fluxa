#pragma once
#include <stdint.h>

int fluxa_chip_open(char *output, int count, int fps_x100, void (*give_back)(int));
void fluxa_chip_released(int buffer);
void fluxa_chip_free(void);
void fluxa_chip_arm(int buffer, int64_t at, int64_t end);
int fluxa_chip_show(int buffer, double period_ns);
int fluxa_chip_end(void);
void fluxa_chip_close(void);
uint32_t fluxa_window_picture(int card);
void fluxa_precise(int on);
