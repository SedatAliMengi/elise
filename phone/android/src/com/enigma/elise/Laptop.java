package com.enigma.elise;

import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.HttpURLConnection;
import java.net.Inet4Address;
import java.net.InetAddress;
import java.net.NetworkInterface;
import java.net.URL;
import java.nio.charset.StandardCharsets;
import java.util.Collections;

/** The way to the Elise on the laptop: the private link if it is on, else the cable. */
final class Laptop {
    private static final int PORT = 14780;
    private static final int MOST = 32 * 1024 * 1024;

    static final class Answer {
        /** 0: nobody answered. */
        final int status;
        final String body;

        Answer(int status, String body) {
            this.status = status;
            this.body = body;
        }
    }

    /** The laptop's address on the private link; empty: cable only. Set when the app is built. */
    private final String address;

    Laptop(String address) {
        this.address = address.trim();
    }

    Answer post(String path, String key, String body) {
        if (!address.isEmpty() && linkIsOn()) {
            Answer a = ask(address, path, key, body);
            if (a != null) return a;
        }
        Answer a = ask("127.0.0.1", path, key, body);
        return a != null ? a : new Answer(0, "");
    }

    /**
     * Whether this phone is on the private link right now. Without it, addresses
     * like the laptop's can belong to a stranger on the mobile network, and the
     * phone's key must not go there.
     */
    private static boolean linkIsOn() {
        try {
            for (NetworkInterface n : Collections.list(NetworkInterface.getNetworkInterfaces())) {
                if (!n.isUp() || !n.getName().startsWith("tun")) continue;
                for (InetAddress a : Collections.list(n.getInetAddresses())) {
                    byte[] b = a.getAddress();
                    if (a instanceof Inet4Address && (b[0] & 0xff) == 100 && (b[1] & 0xc0) == 64) return true;
                }
            }
        } catch (IOException | RuntimeException e) {
            // no list of networks: treat it as off
        }
        return false;
    }

    /** Null: couldn't connect at all, so nothing was sent and the next way may be tried. */
    private static Answer ask(String host, String path, String key, String body) {
        HttpURLConnection c = null;
        try {
            c = (HttpURLConnection) new URL("http", host, PORT, path).openConnection();
            c.setConnectTimeout(3000);
            c.setReadTimeout(12000);
            c.setInstanceFollowRedirects(false);
            c.setUseCaches(false);
            c.setRequestMethod("POST");
            c.setRequestProperty("Host", "localhost:" + PORT); // the only name Elise's door answers to
            c.setRequestProperty("Connection", "close");
            c.setRequestProperty("Content-Type", "application/json");
            if (!key.isEmpty()) c.setRequestProperty("Authorization", "Bearer " + key);
            byte[] out = body.getBytes(StandardCharsets.UTF_8);
            c.setDoOutput(true);
            c.setFixedLengthStreamingMode(out.length);
            try {
                c.connect();
            } catch (IOException e) {
                return null;
            }
            try (OutputStream o = c.getOutputStream()) {
                o.write(out);
            }
            int status = c.getResponseCode();
            InputStream in = status >= 400 ? c.getErrorStream() : c.getInputStream();
            return new Answer(status, in == null ? "" : read(in));
        } catch (IOException | RuntimeException e) {
            return new Answer(0, "");
        } finally {
            if (c != null) c.disconnect();
        }
    }

    private static String read(InputStream in) throws IOException {
        try (InputStream i = in) {
            ByteArrayOutputStream all = new ByteArrayOutputStream();
            byte[] part = new byte[16384];
            for (int n; (n = i.read(part)) > 0; ) {
                if (all.size() + n > MOST) throw new IOException("too much");
                all.write(part, 0, n);
            }
            return new String(all.toByteArray(), StandardCharsets.UTF_8);
        }
    }
}
