package com.renderfi;

import java.io.InputStream;
import java.io.OutputStream;
import java.net.HttpURLConnection;
import java.net.InetAddress;
import java.net.InetSocketAddress;
import java.net.MalformedURLException;
import java.net.ProtocolException;
import java.net.Socket;
import java.net.SocketTimeoutException;
import java.net.URL;
import java.security.cert.X509Certificate;
import java.util.ArrayList;
import javax.net.ssl.HostnameVerifier;
import javax.net.ssl.HttpsURLConnection;
import javax.net.ssl.SSLContext;
import javax.net.ssl.SSLException;
import javax.net.ssl.SSLPeerUnverifiedException;
import javax.net.ssl.SSLSocket;
import javax.net.ssl.SSLSocketFactory;
import javax.net.ssl.TrustManager;
import javax.net.ssl.X509TrustManager;

/**
 * HTTP and TLS for native code (rf-http and rf-net, through rf-jni).
 * Android gives native code no TLS, so Java does it:
 *
 * - {@link Http}: one HTTP exchange with HttpURLConnection. It follows
 *   no redirect unless asked and keeps no cookies (the Rust client does
 *   both).
 * - {@link Conn}: a TCP connection, made TLS on request, as a byte stream.
 *   rf-net speaks the WebSocket protocol over it.
 *
 * Native code calls these methods on its own threads, never on the main
 * thread. No method throws: a failure is kept, and error() gives it as
 * "kind\ttext", where kind is timeout, tls, url, unsupported or io.
 */
public final class Net {
    private Net() {}

    /** A Java exception as "kind\ttext". */
    static String failure(Throwable e) {
        String kind = "io";
        if (e instanceof SocketTimeoutException) {
            kind = "timeout";
        } else if (e instanceof SSLException) {
            kind = "tls";
        } else if (e instanceof MalformedURLException || e instanceof IllegalArgumentException) {
            kind = "url";
        }
        String text = e.getMessage();
        if (text == null || text.isEmpty()) {
            text = e.getClass().getSimpleName();
        }
        return kind + "\t" + text;
    }

    private static SSLSocketFactory trustAll;

    /**
     * A TLS factory that accepts every certificate: only for a request
     * that turned the checks off (danger_accept_invalid_certs). It is set
     * per connection, never as the default.
     */
    static synchronized SSLSocketFactory trustAll() throws Exception {
        if (trustAll == null) {
            TrustManager all = new X509TrustManager() {
                public void checkClientTrusted(X509Certificate[] chain, String auth) {}
                public void checkServerTrusted(X509Certificate[] chain, String auth) {}
                public X509Certificate[] getAcceptedIssuers() { return new X509Certificate[0]; }
            };
            SSLContext context = SSLContext.getInstance("TLS");
            context.init(null, new TrustManager[] { all }, null);
            trustAll = context.getSocketFactory();
        }
        return trustAll;
    }

    static final HostnameVerifier ANY_HOST = (host, session) -> true;

    /**
     * Opens an exchange; nothing is sent yet. headers holds names and
     * values in turn. Times in ms, 0 for none. length: the body's length,
     * -1 for no body, -2 for a body of unknown length (sent chunked).
     */
    public static Http http(String url, String method, String[] headers, int connectMs, int readMs,
            boolean insecure, boolean follow, long length) {
        Http h = new Http();
        try {
            HttpURLConnection c = (HttpURLConnection) new URL(url).openConnection();
            h.c = c;
            c.setInstanceFollowRedirects(follow);
            c.setUseCaches(false);
            c.setConnectTimeout(connectMs);
            c.setReadTimeout(readMs);
            try {
                c.setRequestMethod(method);
            } catch (ProtocolException e) {
                h.error = "unsupported\tthe method " + method + " (Android's HttpURLConnection cannot send it)";
                return h;
            }
            for (int i = 0; i + 1 < headers.length; i += 2) {
                c.addRequestProperty(headers[i], headers[i + 1]);
            }
            if (insecure && c instanceof HttpsURLConnection) {
                HttpsURLConnection s = (HttpsURLConnection) c;
                s.setSSLSocketFactory(trustAll());
                s.setHostnameVerifier(ANY_HOST);
            }
            if (length != -1) {
                c.setDoOutput(true);
                if (length >= 0) {
                    c.setFixedLengthStreamingMode(length);
                } else {
                    c.setChunkedStreamingMode(0);
                }
            }
        } catch (Throwable e) {
            h.error = failure(e);
        }
        return h;
    }

    /** One HTTP exchange. */
    public static final class Http {
        HttpURLConnection c;
        OutputStream out;
        InputStream in;
        volatile String error = "";
        /** cancel() was called: every call fails from now on. */
        volatile boolean cancelled;

        /** The last failure as "kind\ttext", or "". */
        public String error() {
            return error;
        }

        /** Fails when the exchange was cancelled (disconnect does nothing before the connection starts). */
        private void live() throws java.io.IOException {
            if (cancelled) {
                throw new java.io.IOException("cancelled");
            }
        }

        /** Sends n bytes of the body (it connects at the first call). */
        public boolean write(byte[] data, int n) {
            try {
                live();
                if (out == null) {
                    out = c.getOutputStream();
                }
                out.write(data, 0, n);
                return true;
            } catch (Throwable e) {
                error = failure(e);
                return false;
            }
        }

        /** Ends the request and waits for the status; -1 on a failure. */
        public int finish() {
            try {
                live();
                if (c.getDoOutput()) {
                    if (out == null) {
                        out = c.getOutputStream();
                    }
                    out.close();
                }
                return c.getResponseCode();
            } catch (Throwable e) {
                error = failure(e);
                return -1;
            }
        }

        /** The reason phrase, or "". */
        public String message() {
            try {
                String m = c.getResponseMessage();
                return m == null ? "" : m;
            } catch (Throwable e) {
                return "";
            }
        }

        /** The URL of the response (after redirects, when it followed them). */
        public String url() {
            return c.getURL().toString();
        }

        /**
         * The response headers as names and values in turn, in their
         * order. Android's own X-Android-* headers are left out.
         */
        public String[] headers() {
            ArrayList<String> all = new ArrayList<>();
            for (int i = 0; ; i++) {
                String value = c.getHeaderField(i);
                if (value == null) {
                    break;
                }
                String name = c.getHeaderFieldKey(i);
                // the status line has no name
                if (name == null || name.regionMatches(true, 0, "X-Android-", 0, 10)) {
                    continue;
                }
                all.add(name);
                all.add(value);
            }
            return all.toArray(new String[0]);
        }

        /** At most n body bytes into buf: how many, -1 at the end, -2 on a failure. */
        public int read(byte[] buf, int n) {
            try {
                live();
                if (in == null) {
                    in = c.getResponseCode() >= 400 ? c.getErrorStream() : c.getInputStream();
                    if (in == null) {
                        return -1;
                    }
                }
                return in.read(buf, 0, n);
            } catch (Throwable e) {
                error = failure(e);
                return -2;
            }
        }

        /** Stops the exchange from any thread: a blocked call returns. */
        public void cancel() {
            cancelled = true;
            try {
                if (c != null) {
                    c.disconnect();
                }
            } catch (Throwable e) {
                // it is stopped either way
            }
        }

        /** Ends the exchange; a connection read to its end may be used again. */
        public void close() {
            try {
                if (in != null) {
                    in.close();
                } else if (c != null) {
                    c.disconnect();
                }
            } catch (Throwable e) {
                // nothing to do
            }
        }
    }

    /** Connects to host and port, within timeoutMs (0: no limit). */
    public static Conn connect(String host, int port, int timeoutMs) {
        Conn k = new Conn();
        try {
            Socket s = new Socket();
            k.plain = s;
            k.socket = s;
            s.setTcpNoDelay(true);
            s.connect(new InetSocketAddress(host, port), timeoutMs);
            k.in = s.getInputStream();
            k.out = s.getOutputStream();
        } catch (Throwable e) {
            k.error = failure(e);
        }
        return k;
    }

    /** A connection as a byte stream. One thread reads while another writes. */
    public static final class Conn {
        Socket plain;
        Socket socket;
        InputStream in;
        OutputStream out;
        volatile String error = "";

        /** The last failure as "kind\ttext", or "". */
        public String error() {
            return error;
        }

        /** The address it connected to, or "". */
        public String address() {
            InetAddress a = plain.getInetAddress();
            return a == null ? "" : a.getHostAddress();
        }

        /**
         * Makes the connection TLS: the handshake, the certificate and its
         * host name. SSLSocket checks the certificate chain but not the
         * name, so the name is checked here. insecure: no checks.
         */
        public boolean secure(String host, boolean insecure) {
            try {
                SSLSocketFactory f = insecure ? trustAll() : (SSLSocketFactory) SSLSocketFactory.getDefault();
                SSLSocket s = (SSLSocket) f.createSocket(plain, host, plain.getPort(), true);
                s.startHandshake();
                if (!insecure && !HttpsURLConnection.getDefaultHostnameVerifier().verify(host, s.getSession())) {
                    s.close();
                    throw new SSLPeerUnverifiedException("the certificate is not for " + host);
                }
                socket = s;
                in = s.getInputStream();
                out = s.getOutputStream();
                return true;
            } catch (Throwable e) {
                error = failure(e);
                return false;
            }
        }

        /** The limit for each read in ms; 0: none. */
        public void timeout(int ms) {
            try {
                socket.setSoTimeout(ms);
            } catch (Throwable e) {
                // the next read fails and says why
            }
        }

        /** At most n bytes into buf: how many, -1 at the end, -2 on a failure. */
        public int read(byte[] buf, int n) {
            try {
                return in.read(buf, 0, n);
            } catch (Throwable e) {
                error = failure(e);
                return -2;
            }
        }

        /** Sends n bytes. */
        public boolean write(byte[] data, int n) {
            try {
                out.write(data, 0, n);
                out.flush();
                return true;
            } catch (Throwable e) {
                error = failure(e);
                return false;
            }
        }

        /** Closes from any thread: a blocked read returns. */
        public void close() {
            // the plain socket first: that wakes a reader inside TLS
            try {
                plain.close();
            } catch (Throwable e) {
                // closed either way
            }
            try {
                socket.close();
            } catch (Throwable e) {
                // closed either way
            }
        }
    }
}
