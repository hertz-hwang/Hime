# Preserve JNI bridge entry points invoked from libhime_ffi.so
-keep class com.hime.ime.engine.NativeEngine {
    native <methods>;
}
