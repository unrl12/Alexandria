package io.github.unrl12.alexandria.stream;
import android.app.Activity;
import android.app.AlertDialog;
import android.widget.EditText;
import android.text.InputType;
import java.net.URI;
import android.os.Bundle;
import android.view.*;
import android.webkit.*;
import android.security.keystore.*;
import android.util.Base64;
import java.io.*;
import java.util.*;
import java.security.KeyStore;
import javax.crypto.*;
import javax.crypto.spec.GCMParameterSpec;
import java.nio.charset.StandardCharsets;

public final class Reader extends Activity {
 private String origin;
 private String entry;
 private boolean switching;
 private String validate(String input) {
   URI uri = URI.create(input.trim());
   String host = uri.getHost();
   if (!"https".equalsIgnoreCase(uri.getScheme()) || host == null ||
       !host.matches("[A-Za-z0-9.-]+") || uri.getRawUserInfo() != null ||
       uri.getRawQuery() != null || uri.getRawFragment() != null ||
       !("".equals(uri.getRawPath()) || "/".equals(uri.getRawPath())) ||
       uri.getPort() == 0 || uri.getPort() > 65535) {
     throw new IllegalArgumentException();
   }
   int port = uri.getPort();
   return "https://" + host.toLowerCase(Locale.ROOT) + (port == -1 || port == 443 ? "" : ":" + port);
 }

 private void chooseServer() {
   if (switching) return;
   switching = true;
   EditText address = new EditText(this);
   address.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_URI);
   address.setSingleLine(true);
   address.setHint("https://reader.example.org:8792");
   address.setText(origin == null ? "" : origin);
   AlertDialog dialog = new AlertDialog.Builder(this)
       .setTitle("Connect to Alexandria")
       .setMessage("Enter your server’s HTTPS address. Changing servers clears this device’s pairing.")
       .setView(address)
       .setPositiveButton("Connect", null)
       .setNegativeButton("Cancel", null)
       .create();
   dialog.setOnDismissListener(d -> {
     switching = false;
     if (origin == null) finish();
   });
   dialog.show();
   dialog.getButton(AlertDialog.BUTTON_POSITIVE).setOnClickListener(v -> {
     String selected;
     try {
       selected = validate(address.getText().toString());
     } catch (IllegalArgumentException ex) {
       address.setError("Use an HTTPS hostname, optional port and no path.");
       return;
     }
     if (selected.equals(origin)) {
       dialog.dismiss();
       return;
     }
     if (!getPreferences(0).edit().remove("pair").putString("server", selected).commit()) {
       address.setError("Could not save server.");
       return;
     }
     if (origin == null) {
       openServer(selected);
       dialog.dismiss();
     } else {
       dialog.dismiss();
       recreate();
     }
   });
 }
 WebView web;
 private SecretKey key() throws Exception {
   KeyStore ks=KeyStore.getInstance("AndroidKeyStore"); ks.load(null);
   if(ks.containsAlias("reader"))return (SecretKey)ks.getKey("reader",null);
   KeyGenerator kg=KeyGenerator.getInstance("AES","AndroidKeyStore");
   kg.init(new KeyGenParameterSpec.Builder("reader",KeyProperties.PURPOSE_ENCRYPT|KeyProperties.PURPOSE_DECRYPT)
    .setBlockModes("GCM").setEncryptionPaddings("NoPadding").setKeySize(256).build());
   return kg.generateKey();
 }
 public final class Vault {
   @JavascriptInterface public void changeServer() {
     runOnUiThread(() -> { if (!isFinishing() && !isDestroyed()) chooseServer(); });
   }
   @JavascriptInterface public synchronized String load(){
     try{
       String v=getPreferences(0).getString("pair",null);if(v==null)return "";
       String[] p=v.split(":");Cipher c=Cipher.getInstance("AES/GCM/NoPadding");
       c.init(Cipher.DECRYPT_MODE,key(),new GCMParameterSpec(128,Base64.decode(p[0],2)));
       c.updateAAD(origin.getBytes(StandardCharsets.UTF_8));
       return new String(c.doFinal(Base64.decode(p[1],2)),StandardCharsets.UTF_8);
     }catch(Exception e){return "";}
   }
   @JavascriptInterface public synchronized boolean save(String s){
     try{
       if(s.isEmpty())return getPreferences(0).edit().remove("pair").commit();
       if(!s.matches("[a-f0-9]{64}"))return false;
       Cipher c=Cipher.getInstance("AES/GCM/NoPadding");c.init(Cipher.ENCRYPT_MODE,key());
       c.updateAAD(origin.getBytes(StandardCharsets.UTF_8));
       return getPreferences(0).edit().putString("pair",Base64.encodeToString(c.getIV(),2)+":"+Base64.encodeToString(c.doFinal(s.getBytes(StandardCharsets.UTF_8)),2)).commit();
     }catch(Exception e){return false;}
   }
 }
 @Override public void onCreate(Bundle state){
   super.onCreate(state);
   getWindow().setStatusBarColor(0xff101011);
   String previous = getPreferences(0).getString("server", null);
   if (previous == null) chooseServer();
   else openServer(validate(previous));
 }
 private void openServer(String selected) {
   origin = selected;
   entry = origin + "/mobile/index.html";
   web=new WebView(this);web.setBackgroundColor(0xff101011);
   web.setOnApplyWindowInsetsListener((v,i)->{v.setPadding(i.getSystemWindowInsetLeft(),i.getSystemWindowInsetTop(),i.getSystemWindowInsetRight(),i.getSystemWindowInsetBottom());return i.consumeSystemWindowInsets();});
   setContentView(web);
   WebSettings settings=web.getSettings();
   settings.setAllowFileAccess(false);settings.setAllowContentAccess(false);
   settings.setCacheMode(WebSettings.LOAD_NO_CACHE);settings.setMixedContentMode(WebSettings.MIXED_CONTENT_NEVER_ALLOW);
   settings.setDomStorageEnabled(true);settings.setJavaScriptEnabled(true);
   CookieManager.getInstance().setAcceptCookie(false);
   web.addJavascriptInterface(new Vault(),"Pairing");
   web.setWebChromeClient(new WebChromeClient());
   web.setDownloadListener((u,a,d,m,l)->android.widget.Toast.makeText(this,"Downloads go through your server queue.",1).show());
   web.setWebViewClient(new WebViewClient(){
     @Override public boolean shouldOverrideUrlLoading(WebView w,WebResourceRequest r){return !r.getUrl().toString().startsWith(entry+"#");}
     @Override public WebResourceResponse shouldInterceptRequest(WebView w,WebResourceRequest req){
       String url=req.getUrl().toString().split("#",2)[0];
       if(!req.isForMainFrame() && url.startsWith(origin+"/api/v1/"))return null;
       String file=url.equals(entry)?"index.html":url.equals(origin+"/app.js")?"app.js":url.equals(origin+"/style.css")?"style.css":url.equals(origin+"/favicon.ico")?"logo.png":null;
       if(file!=null)try{
         String type=file.endsWith("html")?"text/html":file.endsWith("js")?"application/javascript":file.endsWith("css")?"text/css":"image/png";
         Map<String,String> headers=new HashMap<>();
         headers.put("Cache-Control","no-store");
         headers.put("Content-Security-Policy","default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' blob:; connect-src 'self'; frame-src 'none'; base-uri 'none'; form-action 'none'");
         return new WebResourceResponse(type,file.endsWith("png")?null:"UTF-8",200,"OK",headers,getAssets().open(file));
       }catch(IOException ignored){}
       return new WebResourceResponse("text/plain","UTF-8",403,"Blocked",null,new ByteArrayInputStream(new byte[0]));
     }
   });
   web.loadUrl(entry);
 }
 @Override public void onBackPressed(){if(web != null && web.canGoBack())web.goBack();else super.onBackPressed();}
 @Override protected void onDestroy(){if (web != null) { web.removeJavascriptInterface("Pairing"); web.destroy(); } super.onDestroy();}
}
