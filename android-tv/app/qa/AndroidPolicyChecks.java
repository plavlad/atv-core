package com.corvofeng.fakeatv;

import android.text.InputType;
import android.view.KeyEvent;

/** Standalone JVM checks; Android SDK provides only compile-time numeric constants. */
public final class AndroidPolicyChecks {
    static int checks;
    static void expect(boolean ok) {
        ++checks;
        if (!ok) throw new AssertionError("case " + checks);
    }
    static void edit(String old, int lo, int hi, String chunk, String value, int cursor) {
        TextEdit got = TextEdit.insert(old, lo, hi, chunk);
        expect(got != null && got.value.equals(value) && got.cursor == cursor);
    }
    public static void main(String[] args) {
        expect(TextEdit.acceptsType(InputType.TYPE_CLASS_TEXT));
        expect(TextEdit.acceptsType(InputType.TYPE_CLASS_NUMBER));
        expect(TextEdit.acceptsType(InputType.TYPE_CLASS_PHONE));
        expect(!TextEdit.acceptsType(InputType.TYPE_NULL));
        expect(!TextEdit.acceptsType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_PASSWORD));
        expect(!TextEdit.acceptsType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_WEB_PASSWORD));
        expect(!TextEdit.acceptsType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD));
        expect(!TextEdit.acceptsType(InputType.TYPE_CLASS_NUMBER | InputType.TYPE_NUMBER_VARIATION_PASSWORD));
        expect(TextEdit.snapshot("").value.isEmpty());
        expect(TextEdit.snapshot("  ").value.equals("  "));
        expect(TextEdit.snapshot("X".repeat(32769)) == null);
        edit("abc",1,1," ", "a bc",2);
        edit("АБВГ",3,1,"ё","АёГ",2);
        edit("",0,0,"ТВ","ТВ",2);
        edit("А🙂Б",1,3,"Я","АЯБ",2);
        expect(TextEdit.insert("🙂",-1,-1,"X") == null);
        expect(TextEdit.insert("🙂",1,1,"X") == null);
        expect(TextEdit.insert("a",0,2,"X") == null);
        expect(TextEdit.insert("a",0,0,"") == null);
        expect(TextEdit.insert("X".repeat(32768),0,0,"a") == null);
        expect(MediaKeys.code("play") == KeyEvent.KEYCODE_MEDIA_PLAY);
        expect(MediaKeys.code("play_pause") == KeyEvent.KEYCODE_MEDIA_PLAY_PAUSE);
        expect(MediaKeys.code("toggle") == MediaKeys.code("play_pause"));
        expect(MediaKeys.code("toggle_play_pause") == MediaKeys.code("play_pause"));
        expect(MediaKeys.code("pause") == KeyEvent.KEYCODE_MEDIA_PAUSE);
        expect(MediaKeys.code("next") == KeyEvent.KEYCODE_MEDIA_NEXT);
        expect(MediaKeys.code("prev") == KeyEvent.KEYCODE_MEDIA_PREVIOUS);
        expect(MediaKeys.code("stop") == KeyEvent.KEYCODE_MEDIA_STOP);
        expect(MediaKeys.code("seek") == 0);
        expect(MediaKeys.code("unknown") == 0);
        System.out.println("Passed " + checks + " text-edit and media routing cases.");
    }
}
