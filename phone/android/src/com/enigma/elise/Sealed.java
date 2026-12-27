package com.enigma.elise;

import java.io.DataInputStream;
import java.io.DataOutputStream;
import java.io.IOException;
import java.net.Socket;
import java.nio.charset.StandardCharsets;
import java.security.GeneralSecurityException;
import java.security.MessageDigest;
import java.security.SecureRandom;
import java.util.Arrays;
import javax.crypto.Cipher;
import javax.crypto.Mac;
import javax.crypto.spec.GCMParameterSpec;
import javax.crypto.spec.SecretKeySpec;

/**
 * The sealed conversation with the laptop over Wi-Fi: src-tauri/src/phone_lan.rs, from the other
 * side. The key never leaves the phone; whoever doesn't have it learns nothing and can't pose as
 * the laptop. Plain Java, so phone/test/sealed.mjs can try it on the PC.
 */
final class Sealed {
    static final int PORT = 14781;
    private static final int MOST = 32 * 1024 * 1024;

    private Sealed() {}

    static byte[] random(int n) {
        byte[] b = new byte[n];
        new SecureRandom().nextBytes(b);
        return b;
    }

    private static byte[] mac(String key, String what, byte[]... parts) throws GeneralSecurityException {
        Mac m = Mac.getInstance("HmacSHA256");
        m.init(new SecretKeySpec(key.getBytes(StandardCharsets.UTF_8), "HmacSHA256"));
        m.update(what.getBytes(StandardCharsets.UTF_8));
        for (byte[] p : parts) m.update(p);
        return m.doFinal();
    }

    /** Every message has a key of its own, so the counter can stay zero. */
    private static byte[] run(int mode, byte[] once, byte[] text) throws GeneralSecurityException {
        Cipher c = Cipher.getInstance("AES/GCM/NoPadding");
        c.init(mode, new SecretKeySpec(once, "AES"), new GCMParameterSpec(128, new byte[12]));
        return c.doFinal(text);
    }

    /** What the phone calls out to find the laptop. */
    static byte[] call(String key, byte[] random) throws GeneralSecurityException {
        byte[] out = Arrays.copyOf(random, 48);
        System.arraycopy(mac(key, "elise 1 find", random), 0, out, 16, 32);
        return out;
    }

    /** Is this the laptop's answer to that call? */
    static boolean here(String key, byte[] random, byte[] answer) throws GeneralSecurityException {
        return MessageDigest.isEqual(mac(key, "elise 1 here", random), answer);
    }

    /** Asks and gets the answer. Throws if the other end isn't the paired laptop. */
    static String talk(Socket s, String key, String body) throws IOException, GeneralSecurityException {
        DataInputStream in = new DataInputStream(s.getInputStream());
        byte[] laptop = new byte[32];
        in.readFully(laptop);
        byte[] phone = random(32);
        byte[] sealed = run(Cipher.ENCRYPT_MODE, mac(key, "elise 1 ask", laptop, phone), body.getBytes(StandardCharsets.UTF_8));
        DataOutputStream out = new DataOutputStream(s.getOutputStream());
        byte[] all = new byte[36 + sealed.length];
        System.arraycopy(phone, 0, all, 0, 32);
        for (int i = 0; i < 4; i++) all[32 + i] = (byte) (sealed.length >>> (24 - 8 * i));
        System.arraycopy(sealed, 0, all, 36, sealed.length);
        out.write(all);
        out.flush();
        int n = in.readInt();
        if (n < 16 || n > MOST) throw new IOException("not Elise");
        // Grows with what really arrives: a stranger can't ask for 32 MB with four bytes.
        java.io.ByteArrayOutputStream got = new java.io.ByteArrayOutputStream();
        byte[] part = new byte[16384];
        while (got.size() < n) {
            int r = in.read(part, 0, Math.min(part.length, n - got.size()));
            if (r < 0) throw new IOException("cut off");
            got.write(part, 0, r);
        }
        return new String(run(Cipher.DECRYPT_MODE, mac(key, "elise 1 answer", laptop, phone), got.toByteArray()), StandardCharsets.UTF_8);
    }
}
