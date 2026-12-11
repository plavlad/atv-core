package com.corvofeng.fakeatv;

import android.view.KeyEvent;

final class MediaKeys {
    private MediaKeys() {}

    static int code(String command) {
        switch (command) {
            case "play": return KeyEvent.KEYCODE_MEDIA_PLAY;
            case "pause": return KeyEvent.KEYCODE_MEDIA_PAUSE;
            case "toggle": case "toggle_play_pause": case "play_pause": return KeyEvent.KEYCODE_MEDIA_PLAY_PAUSE;
            case "next": return KeyEvent.KEYCODE_MEDIA_NEXT;
            case "prev": return KeyEvent.KEYCODE_MEDIA_PREVIOUS;
            case "stop": return KeyEvent.KEYCODE_MEDIA_STOP;
            default: return 0; // seek needs a real session, never send a different command
        }
    }
}
