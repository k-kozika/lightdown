package jp.kozika.lightdown;

import android.app.NativeActivity;
import android.content.ClipData;
import android.content.Intent;
import android.database.Cursor;
import android.net.Uri;
import android.provider.DocumentsContract;
import android.provider.DocumentsContract.Document;
import android.provider.OpenableColumns;

import org.json.JSONArray;

import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.util.HashSet;
import java.util.Set;
import java.util.concurrent.CompletableFuture;
import java.util.concurrent.atomic.AtomicReference;

/** Only this activity knows about SAF documents. Rust receives relative names
 * and numbered snapshots under the app's private staging directory. */
public final class MainActivity extends NativeActivity {
    private static final int PICK = 101;
    private final AtomicReference<CompletableFuture<Intent>> pending = new AtomicReference<>();

    @Override protected void onActivityResult(int request, int status, Intent data) {
        super.onActivityResult(request, status, data);
        if (request == PICK) {
            CompletableFuture<Intent> f = pending.getAndSet(null);
            if (f != null) f.complete(status == RESULT_OK ? data : null);
        }
    }

    @Override protected void onDestroy() {
        CompletableFuture<Intent> f = pending.getAndSet(null);
        if (f != null) f.complete(null);
        super.onDestroy();
    }

    // Called from a dedicated Rust worker, never from the activity UI thread.
    public String transfer(String mode, String path, String json) {
        CompletableFuture<Intent> result = new CompletableFuture<>();
        if (!pending.compareAndSet(null, result)) return "picker_busy";
        try {
            JSONArray names = new JSONArray(json);
            File staging = new File(path);
            Intent intent;
            switch (mode) {
                case "files":
                    intent = new Intent(Intent.ACTION_OPEN_DOCUMENT)
                        .addCategory(Intent.CATEGORY_OPENABLE).setType("*/*")
                        .putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true);
                    break;
                case "file":
                    intent = new Intent(Intent.ACTION_CREATE_DOCUMENT)
                        .addCategory(Intent.CATEGORY_OPENABLE).setType("application/octet-stream")
                        .putExtra(Intent.EXTRA_TITLE, new File(names.getString(0)).getName());
                    break;
                default: intent = new Intent(Intent.ACTION_OPEN_DOCUMENT_TREE);
            }
            runOnUiThread(() -> {
                try {
                    if (isDestroyed() || isFinishing()) result.complete(null);
                    else startActivityForResult(intent, PICK);
                } catch (Exception e) { result.completeExceptionally(e); }
            });
            Intent response = result.get();
            if (response == null || !staging.isDirectory()) return "[]";
            Uri uri = response.getData();
            switch (mode) {
                case "files":
                    ClipData clip = response.getClipData();
                    int count = clip == null ? 1 : clip.getItemCount();
                    for (int i=0; i<count; i++) {
                        Uri item = clip == null ? uri : clip.getItemAt(i).getUri();
                        snapshot(staging, names, item, displayName(item));
                    }
                    break;
                case "folder":
                    Uri root = rootDocument(uri);
                    walk(staging, names, root, displayName(root), new HashSet<>());
                    break;
                case "file":
                    write(staging, names.getString(0), uri);
                    break;
                case "tree":
                    for (int i=0; i<names.length(); i++) {
                        String name = names.getString(i);
                        Uri parent = rootDocument(uri);
                        String[] parts = name.split("/");
                        for (int j=0; j<parts.length-1; j++) parent = child(parent, parts[j], true);
                        write(staging, name, child(parent, parts[parts.length-1], false));
                    }
                    break;
            }
            return names.toString();
        } catch (Exception e) {
            return "error:" + e.getMessage();
        } finally {
            pending.compareAndSet(result, null);
        }
    }

    private Uri rootDocument(Uri tree) {
        return DocumentsContract.buildDocumentUriUsingTree(tree, DocumentsContract.getTreeDocumentId(tree));
    }

    private String part(String name) throws IOException {
        if (name == null || name.isEmpty() || name.equals(".") || name.equals("..")
                || name.contains("/") || name.contains("\\")) throw new IOException("Invalid document name");
        return name;
    }

    private String displayName(Uri doc) throws Exception {
        try (Cursor c = getContentResolver().query(doc, new String[]{OpenableColumns.DISPLAY_NAME},null,null,null)) {
            if (c == null || !c.moveToFirst()) throw new IOException("Missing document name");
            return part(c.getString(0));
        }
    }

    private Cursor children(Uri dir) throws IOException {
        Uri list = DocumentsContract.buildChildDocumentsUriUsingTree(dir,DocumentsContract.getDocumentId(dir));
        Cursor c = getContentResolver().query(list,new String[]{Document.COLUMN_DOCUMENT_ID,
            Document.COLUMN_DISPLAY_NAME,Document.COLUMN_MIME_TYPE},null,null,null);
        if (c == null) throw new IOException("Cannot read folder");
        return c;
    }

    private void walk(File staging, JSONArray names, Uri dir, String prefix, Set<String> visited) throws Exception {
        if (prefix.length()>255 || !visited.add(DocumentsContract.getDocumentId(dir)))
            throw new IOException("Invalid folder hierarchy");
        try (Cursor c = children(dir)) {
            while (c.moveToNext()) {
                Uri item = DocumentsContract.buildDocumentUriUsingTree(dir,c.getString(0));
                String name = prefix + "/" + part(c.getString(1));
                if (Document.MIME_TYPE_DIR.equals(c.getString(2))) walk(staging,names,item,name,visited);
                else snapshot(staging,names,item,name);
            }
        }
    }

    private void snapshot(File staging, JSONArray names, Uri item, String name) throws Exception {
        if (names.length() >= 4096) throw new IOException("Too many files");
        try (InputStream in = getContentResolver().openInputStream(item);
             OutputStream out = new FileOutputStream(new File(staging, Integer.toString(names.length())))) {
            copy(staging,in,out);
        }
        names.put(name);
    }

    private Uri child(Uri parent, String name, boolean directory) throws Exception {
        try (Cursor c = children(parent)) {
            while (c.moveToNext()) {
                if (!name.equals(c.getString(1))) continue;
                if (directory && Document.MIME_TYPE_DIR.equals(c.getString(2)))
                    return DocumentsContract.buildDocumentUriUsingTree(parent,c.getString(0));
                throw new IOException(name + " already exists");
            }
        }
        Uri created = DocumentsContract.createDocument(getContentResolver(),parent,
            directory ? Document.MIME_TYPE_DIR : "application/octet-stream",name);
        if (created == null) throw new IOException("Cannot create "+name);
        return created;
    }

    private void write(File staging, String name, Uri target) throws Exception {
        try (InputStream in = new FileInputStream(new File(staging,name));
             OutputStream out = getContentResolver().openOutputStream(target,"w")) {
            copy(staging,in,out);
        } catch (Exception e) {
            try { DocumentsContract.deleteDocument(getContentResolver(),target); }
            catch (Exception ignored) { }
            throw new IOException(name + ": " + e.getMessage(),e);
        }
    }

    private static void copy(File staging, InputStream in, OutputStream out) throws IOException {
        if (in == null || out == null) throw new IOException("Document unavailable");
        byte[] block = new byte[128*1024];
        for (int n; (n=in.read(block))!=-1;) {
            if (!staging.isDirectory()) throw new IOException("Cancelled");
            out.write(block,0,n);
        }
    }
}
