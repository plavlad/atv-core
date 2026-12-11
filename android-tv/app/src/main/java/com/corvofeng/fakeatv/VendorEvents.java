package com.corvofeng.fakeatv;

import java.nio.ByteBuffer;
import java.nio.ByteOrder;

/** Wire layout only for the existing optional remote receiver; no device detection/probing. */
final class VendorEvents {
    private VendorEvents() {}

    static boolean matches(String name, boolean hasKnownLayout, boolean characterDevice) {
        return characterDevice && hasKnownLayout && "fdd70030.pwm".equals(name);
    }

    static byte[] keyPress(int code, boolean is64Bit) {
        // Linux input_event's timeval is two native words (16 or 8 bytes).
        int recordBytes = is64Bit ? 24 : 16;
        ByteBuffer bytes = ByteBuffer.allocate(4 * recordBytes).order(ByteOrder.nativeOrder());
        put(bytes, recordBytes, 1, code, 1);
        put(bytes, recordBytes, 0, 0, 0);
        put(bytes, recordBytes, 1, code, 0);
        put(bytes, recordBytes, 0, 0, 0);
        return bytes.array();
    }

    private static void put(ByteBuffer out, int stride, int kind, int code, int value) {
        out.position(out.position() + stride - 8); // newly allocated, zeroed timeval
        out.putShort((short)kind).putShort((short)code).putInt(value);
    }
}
