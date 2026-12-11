package com.corvofeng.fakeatv;

import android.text.InputType;

/** Pure decisions; do not read field contents before checking its eligibility. */
final class TextEdit {
    final String value;
    final int cursor;
    private static final int LIMIT = 32_768;

    private TextEdit(String value, int cursor) {
        this.value = value;
        this.cursor = cursor;
    }

    static boolean acceptsType(int type) {
        int cls = type & InputType.TYPE_MASK_CLASS;
        int variant = type & InputType.TYPE_MASK_VARIATION;
        if (cls == InputType.TYPE_CLASS_TEXT) {
            return variant != InputType.TYPE_TEXT_VARIATION_PASSWORD
                    && variant != InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD
                    && variant != InputType.TYPE_TEXT_VARIATION_WEB_PASSWORD;
        }
        if (cls == InputType.TYPE_CLASS_NUMBER) return variant != InputType.TYPE_NUMBER_VARIATION_PASSWORD;
        return cls == InputType.TYPE_CLASS_PHONE || cls == InputType.TYPE_CLASS_DATETIME;
    }

    // Snapshot may deliberately be empty; insertion needs a known, valid selection.
    static TextEdit snapshot(String value) {
        return value.length() <= LIMIT ? new TextEdit(value, -1) : null;
    }

    static TextEdit insert(CharSequence before, int start, int end, String chunk) {
        int lo = Math.min(start, end), hi = Math.max(start, end);
        if (chunk.isEmpty() || lo < 0 || hi > before.length()
                || before.length() > LIMIT || chunk.length() > LIMIT
                || before.length() - (hi - lo) + chunk.length() > LIMIT
                || splitsSurrogate(before, lo) || splitsSurrogate(before, hi)) return null;
        return new TextEdit(before.subSequence(0, lo).toString() + chunk
                + before.subSequence(hi, before.length()), lo + chunk.length());
    }

    private static boolean splitsSurrogate(CharSequence text, int at) {
        return at > 0 && at < text.length() && Character.isSurrogatePair(text.charAt(at - 1), text.charAt(at));
    }
}
