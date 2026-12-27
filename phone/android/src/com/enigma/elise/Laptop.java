package com.enigma.elise;

import android.content.Context;
import android.net.ConnectivityManager;
import android.net.LinkAddress;
import android.net.LinkProperties;
import android.net.Network;
import android.net.NetworkCapabilities;
import android.util.Log;
import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.DatagramPacket;
import java.net.DatagramSocket;
import java.net.HttpURLConnection;
import java.net.Inet4Address;
import java.net.InetAddress;
import java.net.InetSocketAddress;
import java.net.InterfaceAddress;
import java.net.NetworkInterface;
import java.net.Socket;
import java.net.SocketTimeoutException;
import java.net.URL;
import java.nio.charset.StandardCharsets;
import java.security.GeneralSecurityException;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Collections;
import java.util.List;

/** The ways to the Elise on the laptop: the cable, else the network both are on. */
final class Laptop {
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

    private Laptop() {}

    static Answer sync(Context c, String key, String body) {
        Answer a = cable("/api/sync", key, body);
        if (a.status != 0) return a;
        String s = wifi(c, key, body);
        return s == null ? a : new Answer(200, s);
    }

    /** Only over the cable: the code would be readable on the network. */
    static Answer pair(String body) {
        return cable("/api/pair", "", body);
    }

    // ---------- the cable (adb reverse) ----------

    private static Answer cable(String path, String key, String body) {
        HttpURLConnection c = null;
        try {
            c = (HttpURLConnection) new URL("http", "127.0.0.1", 14780, path).openConnection();
            c.setConnectTimeout(2000);
            c.setReadTimeout(12000);
            c.setInstanceFollowRedirects(false);
            c.setUseCaches(false);
            c.setRequestMethod("POST");
            c.setRequestProperty("Connection", "close");
            c.setRequestProperty("Content-Type", "application/json");
            if (!key.isEmpty()) c.setRequestProperty("Authorization", "Bearer " + key);
            byte[] out = body.getBytes(StandardCharsets.UTF_8);
            c.setDoOutput(true);
            c.setFixedLengthStreamingMode(out.length);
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

    // ---------- the network ----------

    /** One network this phone is on: home Wi-Fi, or its own hotspot (then without a Network). */
    private static final class Net {
        final Network network;
        final Inet4Address me;
        final int bits;

        Net(Network network, Inet4Address me, int bits) {
            this.network = network;
            this.me = me;
            this.bits = bits;
        }

        private int mask() {
            return bits == 0 ? 0 : -1 << (32 - bits);
        }

        boolean has(InetAddress a) {
            return a instanceof Inet4Address && (number(a) & mask()) == (number(me) & mask());
        }

        InetAddress everyone() throws IOException {
            int n = number(me) | ~mask();
            return InetAddress.getByAddress(new byte[] {(byte) (n >> 24), (byte) (n >> 16), (byte) (n >> 8), (byte) n});
        }

        private static int number(InetAddress a) {
            byte[] b = a.getAddress();
            return (b[0] & 255) << 24 | (b[1] & 255) << 16 | (b[2] & 255) << 8 | (b[3] & 255);
        }
    }

    /** Never the mobile network or a VPN: only networks with neighbours. */
    @SuppressWarnings("deprecation") // the replacement only tells about changes, not what is there now
    private static List<Net> nets(Context c) {
        List<Net> out = new ArrayList<>();
        ConnectivityManager cm = c.getSystemService(ConnectivityManager.class);
        for (Network n : cm.getAllNetworks()) {
            NetworkCapabilities can = cm.getNetworkCapabilities(n);
            LinkProperties link = cm.getLinkProperties(n);
            if (can == null || link == null || can.hasTransport(NetworkCapabilities.TRANSPORT_VPN)) continue;
            if (!can.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) && !can.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET)) continue;
            for (LinkAddress a : link.getLinkAddresses()) add(out, n, a.getAddress(), a.getPrefixLength());
        }
        try {
            for (NetworkInterface i : Collections.list(NetworkInterface.getNetworkInterfaces())) {
                if (!i.isUp() || i.isLoopback() || i.isPointToPoint()) continue;
                for (InterfaceAddress a : i.getInterfaceAddresses()) if (a.getBroadcast() != null) add(out, null, a.getAddress(), a.getNetworkPrefixLength());
            }
        } catch (IOException | RuntimeException e) {
            // what was found so far has to do
        }
        return out;
    }

    private static void add(List<Net> out, Network n, InetAddress a, int bits) {
        if (!(a instanceof Inet4Address) || !a.isSiteLocalAddress() || bits < 8 || bits > 30) return;
        for (Net o : out) if (o.me.equals(a)) return;
        out.add(new Net(n, (Inet4Address) a, bits));
    }

    /** Null: the laptop isn't on any network this phone is on. */
    private static String wifi(Context c, String key, String body) {
        List<Net> nets = nets(c);
        // Where it was last time, or where it said it would be.
        String last = Store.prefs(c).getString("host", "");
        try {
            if (!last.isEmpty()) {
                InetAddress a = InetAddress.getByName(last);
                for (Net n : nets) {
                    String r = n.has(a) ? talk(n, a, key, body) : null;
                    if (r != null) return r;
                }
            }
        } catch (IOException e) {
            // look for it instead
        }
        for (Net n : nets) {
            InetAddress a = find(n, key);
            String r = a == null ? null : talk(n, a, key, body);
            if (r == null) continue;
            Store.prefs(c).edit().putString("host", a.getHostAddress()).apply();
            return r;
        }
        return null;
    }

    private static String talk(Net n, InetAddress a, String key, String body) {
        try (Socket s = n.network == null ? new Socket() : n.network.getSocketFactory().createSocket()) {
            // Home Wi-Fi loses a packet now and then; it is sent again after 1 and after 3 seconds.
            s.connect(new InetSocketAddress(a, Sealed.PORT), 4000);
            s.setSoTimeout(12000);
            return Sealed.talk(s, key, body);
        } catch (IOException | GeneralSecurityException | RuntimeException e) {
            Log.w("Elise", "no exchange over " + (n.network == null ? "hotspot" : "Wi-Fi") + ": " + e);
            return null;
        }
    }

    /** Calls out on that network; only the paired laptop understands, and only it can answer. */
    private static InetAddress find(Net n, String key) {
        try (DatagramSocket s = new DatagramSocket(null)) {
            if (n.network != null) n.network.bindSocket(s);
            s.bind(new InetSocketAddress(n.me, 0));
            s.setBroadcast(true);
            s.setSoTimeout(400);
            byte[] random = Sealed.random(16);
            byte[] call = Sealed.call(key, random);
            byte[] buf = new byte[64];
            for (int i = 0; i < 3; i++) {
                s.send(new DatagramPacket(call, call.length, n.everyone(), Sealed.PORT));
                long until = System.nanoTime() + 400_000_000L;
                while (System.nanoTime() < until) {
                    DatagramPacket p = new DatagramPacket(buf, buf.length);
                    try {
                        s.receive(p);
                    } catch (SocketTimeoutException e) {
                        break;
                    }
                    if (Sealed.here(key, random, Arrays.copyOf(buf, p.getLength()))) return p.getAddress();
                }
            }
        } catch (IOException | GeneralSecurityException | RuntimeException e) {
            // no way out on this one
        }
        return null;
    }
}
