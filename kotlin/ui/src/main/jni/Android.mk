LOCAL_PATH := $(call my-dir)

include $(CLEAR_VARS)
LOCAL_MODULE := gifclock
LOCAL_SRC_FILES := gif_clock.c
LOCAL_LDLIBS := -ljnigraphics
LOCAL_LDFLAGS := -Wl,-z,max-page-size=16384
include $(BUILD_SHARED_LIBRARY)
