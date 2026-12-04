/*
 * The straight way to the screen: see direct.cpp.
 */
#ifndef TEMINO_DIRECT_H
#define TEMINO_DIRECT_H

#include <DirectWindow.h>


// From the window's DirectConnected(). `top` is where the terminal view
// starts in the window (below the menu bar). True when the view has direct
// access now, and so wants its picture drawn again.
bool direct_connected(direct_buffer_info* info, int32 top);

void direct_set_screen_height(int32 height);

// The last frame went to the screen directly: there is no bitmap of it.
bool direct_shown();
void direct_set_shown(bool shown);

#endif	// TEMINO_DIRECT_H
