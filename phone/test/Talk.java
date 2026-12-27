package com.enigma.elise;

import java.net.DatagramPacket;
import java.net.DatagramSocket;
import java.net.InetAddress;
import java.net.Socket;
import java.util.Arrays;

/** Used by sealed.mjs: the app's own Sealed.java against the practice Elise, on this PC. */
public class Talk {
    public static void main(String[] a) throws Exception {
        int port = Integer.parseInt(a[0]);
        InetAddress me = InetAddress.getByName("127.0.0.1");
        for (String key : new String[] {a[1], "0".repeat(64)}) {
            String found = "silent";
            byte[] random = Sealed.random(16);
            byte[] call = Sealed.call(key, random);
            try (DatagramSocket s = new DatagramSocket()) {
                s.setSoTimeout(800);
                s.send(new DatagramPacket(call, call.length, me, port));
                DatagramPacket p = new DatagramPacket(new byte[64], 64);
                s.receive(p);
                found = Sealed.here(key, random, Arrays.copyOf(p.getData(), p.getLength())) ? "found" : "impostor";
            } catch (java.net.SocketTimeoutException e) {
                // silent
            }
            String said;
            try (Socket s = new Socket(me, port)) {
                s.setSoTimeout(8000);
                said = Sealed.talk(s, key, a[2]);
            } catch (Exception e) {
                said = "refused";
                System.err.println(e);
            }
            System.out.println(found + " " + said);
        }
    }
}
