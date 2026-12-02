// The app's own content provider: it gives other apps read access to
// files in the app's files and cache folders, as content:// URLs. Android
// stops an app that hands out file:// URLs (FileUriExposedException), so
// opening and sharing a file (RenderfiActivity.openFile, share) go through
// here, with a read grant on the intent. Not exported: only apps that got
// a grant for a URL can read it, and only that file.
//
// The URL of a file is content://<package>.files/<root>/<path>, where
// <root> is "files" (getFilesDir, $HOME of the app) or "cache"
// (getCacheDir, $XDG_CACHE_HOME). scripts/build_android.sh puts it in the
// manifest:
//
//   <provider android:name="com.renderfi.Files" android:authorities="<package>.files"
//       android:exported="false" android:grantUriPermissions="true"/>
//
// Also the MIME types of names and extensions (MimeTypeMap), for the
// activity's document picker and intents.
package com.renderfi;

import android.content.ContentProvider;
import android.content.ContentValues;
import android.content.Context;
import android.database.Cursor;
import android.database.MatrixCursor;
import android.net.Uri;
import android.os.ParcelFileDescriptor;
import android.provider.OpenableColumns;
import android.webkit.MimeTypeMap;
import java.io.File;
import java.io.FileNotFoundException;
import java.io.IOException;
import java.util.ArrayList;
import java.util.List;
import java.util.Locale;

public class Files extends ContentProvider {
    /** The content:// URL of `f`, or null when it is not in the app's
     *  files or cache folder. */
    public static Uri uriFor(Context c, File f) {
        try {
            String path = f.getCanonicalPath();
            String[][] roots = { { "files", c.getFilesDir().getCanonicalPath() }, { "cache", c.getCacheDir().getCanonicalPath() } };
            for (String[] r : roots) {
                if (!path.startsWith(r[1] + "/")) continue;
                Uri.Builder b = new Uri.Builder().scheme("content").authority(c.getPackageName() + ".files").appendPath(r[0]);
                for (String part : path.substring(r[1].length() + 1).split("/")) b.appendPath(part);
                return b.build();
            }
        } catch (IOException e) {
            // no canonical path: not served
        }
        return null;
    }

    /** The MIME type of a file name (by its extension), or
     *  application/octet-stream. */
    public static String mimeType(String name) {
        int dot = name.lastIndexOf('.');
        String t = dot < 0 ? null : MimeTypeMap.getSingleton().getMimeTypeFromExtension(name.substring(dot + 1).toLowerCase(Locale.ROOT));
        return t == null ? "application/octet-stream" : t;
    }

    /** The MIME types of extensions ("png") and MIME types ("image/png"),
     *  for a picker. Null: every file (no types, or an extension that
     *  Android does not know, which would hide those files). */
    public static String[] mimeTypes(String[] types) {
        if (types == null || types.length == 0) return null;
        ArrayList<String> out = new ArrayList<>();
        for (String t : types) {
            String m = t.contains("/") ? t : MimeTypeMap.getSingleton().getMimeTypeFromExtension(t.toLowerCase(Locale.ROOT));
            if (m == null) return null;
            if (!out.contains(m)) out.add(m);
        }
        return out.toArray(new String[0]);
    }

    /** The file of a URL of ours; FileNotFoundException for any other
     *  (a path that leaves its root with "..", another root). */
    private File fileOf(Uri uri) throws FileNotFoundException {
        Context c = getContext();
        List<String> parts = uri.getPathSegments();
        if (c == null || parts.size() < 2) throw new FileNotFoundException(uri.toString());
        File root;
        switch (parts.get(0)) {
            case "files": root = c.getFilesDir(); break;
            case "cache": root = c.getCacheDir(); break;
            default: throw new FileNotFoundException(uri.toString());
        }
        try {
            String base = root.getCanonicalPath();
            File f = new File(root, String.join("/", parts.subList(1, parts.size())));
            String path = f.getCanonicalPath();
            if (!path.startsWith(base + "/") || !f.isFile()) throw new FileNotFoundException(uri.toString());
            return new File(path);
        } catch (IOException e) {
            throw new FileNotFoundException(uri.toString());
        }
    }

    @Override
    public boolean onCreate() {
        return true;
    }

    @Override
    public String getType(Uri uri) {
        List<String> parts = uri.getPathSegments();
        return parts.isEmpty() ? null : mimeType(parts.get(parts.size() - 1));
    }

    @Override
    public ParcelFileDescriptor openFile(Uri uri, String mode) throws FileNotFoundException {
        if (!"r".equals(mode)) throw new FileNotFoundException("read only: " + uri);
        return ParcelFileDescriptor.open(fileOf(uri), ParcelFileDescriptor.MODE_READ_ONLY);
    }

    /** The name and the size: what share targets ask for. */
    @Override
    public Cursor query(Uri uri, String[] projection, String selection, String[] args, String order) {
        File f;
        try {
            f = fileOf(uri);
        } catch (FileNotFoundException e) {
            return null;
        }
        String[] columns = projection != null ? projection : new String[] { OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE };
        ArrayList<String> names = new ArrayList<>();
        ArrayList<Object> values = new ArrayList<>();
        for (String col : columns) {
            if (OpenableColumns.DISPLAY_NAME.equals(col)) {
                names.add(col);
                values.add(f.getName());
            } else if (OpenableColumns.SIZE.equals(col)) {
                names.add(col);
                values.add(f.length());
            }
        }
        MatrixCursor cursor = new MatrixCursor(names.toArray(new String[0]), 1);
        cursor.addRow(values.toArray());
        return cursor;
    }

    @Override
    public Uri insert(Uri uri, ContentValues values) {
        throw new UnsupportedOperationException("read only");
    }

    @Override
    public int update(Uri uri, ContentValues values, String selection, String[] args) {
        throw new UnsupportedOperationException("read only");
    }

    @Override
    public int delete(Uri uri, String selection, String[] args) {
        throw new UnsupportedOperationException("read only");
    }
}
