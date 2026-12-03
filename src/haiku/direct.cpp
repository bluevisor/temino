/*
 * The straight way to the screen. Where the Vulkan driver can write to the
 * screen's memory (a real GPU's driver, given that memory as a buffer),
 * Temino's window hands the frame buffer out as any BDirectWindow does, and
 * the GPU copies each frame into the visible parts of the window itself:
 * no copy back into host memory, none into a bitmap, none by the app_server.
 */

#include "direct.h"

#include <Locker.h>

#include <algorithm>
#include <atomic>
#include <vector>


extern "C" {

// Where a frame goes on the screen.
struct TeminoDirect {
	uint8_t* bits;			// the screen's first pixel
	int32_t bytes_per_row;
	int32_t screen_height;
	int32_t left;			// the terminal view, in screen pixels
	int32_t top;
	int32_t width;
	int32_t height;
	int32_t clip_count;		// its visible parts: left, top, right, bottom
	const clipping_rect* clips;	// (inclusive, screen pixels)
};

}


// Direct access as DirectConnected() last described it. sLock is held by the
// core thread from temino_direct_begin() to temino_direct_end(), which is
// while the GPU writes a frame to the screen: DirectConnected() waits for
// it, as the app_server requires.
static BLocker sLock("temino direct");
static bool sConnected;
static uint8* sBits;
static int32 sBytesPerRow;
static clipping_rect sView;
static std::vector<clipping_rect> sClips;
static int32 sClipBottom;
static std::atomic<int32> sScreenHeight(0);
static std::atomic<bool> sShown(false);


// The app_server says where the window is in the frame buffer and which
// parts of it show, each time that changes, and takes the access away
// (B_DIRECT_STOP) before it moves anything. It waits for this to return, so
// nothing here may ask the app_server for anything.
bool
direct_connected(direct_buffer_info* info, int32 top)
{
	bool connected = false;
	sLock.Lock();
	switch (info->buffer_state & B_DIRECT_MODE_MASK) {
		case B_DIRECT_START:
		case B_DIRECT_MODIFY:
		{
			sBits = (uint8*)info->bits;
			sBytesPerRow = info->bytes_per_row;
			sView = info->window_bounds;
			sView.top += top;
			sClips.clear();
			sClipBottom = 0;
			for (uint32 i = 0; i < info->clip_list_count; i++) {
				clipping_rect clip = info->clip_list[i];
				clip.left = std::max(clip.left, sView.left);
				clip.top = std::max(clip.top, sView.top);
				clip.right = std::min(clip.right, sView.right);
				clip.bottom = std::min(clip.bottom, sView.bottom);
				if (clip.left < 0 || clip.left > clip.right
					|| clip.top < 0 || clip.top > clip.bottom) {
					continue;
				}
				sClips.push_back(clip);
				sClipBottom = std::max(sClipBottom, clip.bottom);
			}
			sConnected = info->bits != NULL && info->bits_per_pixel == 32
				&& (info->pixel_format == B_RGB32
					|| info->pixel_format == B_RGBA32);
			connected = sConnected;
			break;
		}
		default:
			sConnected = false;
			break;
	}
	sLock.Unlock();
	return connected;
}


void
direct_set_screen_height(int32 height)
{
	sScreenHeight.store(height);
}


bool
direct_shown()
{
	return sShown.load();
}


void
direct_set_shown(bool shown)
{
	sShown.store(shown);
}


extern "C" {


// True when the window has direct access now and some of the terminal
// shows. `out` then says where the terminal view is and which parts of it
// show, and stays true until temino_direct_end(), which must follow once the
// writing is over (`drawn`: a frame was written). Nothing but drawing in
// between: the app_server waits on this to move or cover the window.
bool
temino_direct_begin(TeminoDirect* out)
{
	sLock.Lock();
	int32 screenHeight = sScreenHeight.load();
	if (!sConnected || sClips.empty() || sClipBottom >= screenHeight) {
		sLock.Unlock();
		return false;
	}
	out->bits = sBits;
	out->bytes_per_row = sBytesPerRow;
	out->screen_height = screenHeight;
	out->left = sView.left;
	out->top = sView.top;
	out->width = sView.right - sView.left + 1;
	out->height = sView.bottom - sView.top + 1;
	out->clip_count = (int32)sClips.size();
	out->clips = sClips.data();
	return true;
}


void
temino_direct_end(bool drawn)
{
	if (drawn)
		sShown.store(true);
	sLock.Unlock();
}


}
