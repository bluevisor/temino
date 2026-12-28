// macOS: the name of the Wi-Fi network, for the wall display
// (src/display/wifi.rs). macOS tells it only to an app that may know where
// you are, so that is what it asks you for.

#import <CoreLocation/CoreLocation.h>
#import <CoreWLAN/CoreWLAN.h>

#include <stdbool.h>
#include <string.h>

// Made on the main thread, whose run loop hears the answer, and kept.
static CLLocationManager* sManager;

// Asks for permission, once: macOS remembers the answer.
void
temino_wifi_ask(void)
{
	dispatch_async(dispatch_get_main_queue(), ^{
		if (sManager == nil)
			sManager = [CLLocationManager new];
		if (sManager.authorizationStatus == kCLAuthorizationStatusNotDetermined)
			[sManager requestWhenInUseAuthorization];
	});
}

// 1 with the name in `out`; 0 when there's none to tell (Wi-Fi is off, or not
// connected); -1 when macOS withholds it.
int
temino_wifi_name(char* out, size_t size)
{
	@autoreleasepool {
		CWInterface* wifi = CWWiFiClient.sharedWiFiClient.interface;
		NSString* name = wifi.ssid;
		if (name != nil)
			return strlcpy(out, name.UTF8String, size) < size ? 1 : 0;
		// Connected to something it won't name.
		return wifi.wlanChannel != nil && wifi.transmitRate > 0 ? -1 : 0;
	}
}
