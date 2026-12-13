# Rust 核心按名字找 JNI 方法（Java_app_airhand_android_core_Native_*）
-keep class app.airhand.android.core.Native { *; }
-keepclasseswithmembernames class * {
    native <methods>;
}
# Rust 经 JNI 回调 SafBridge.openFd 按需打开只读文件句柄
-keep class app.airhand.android.core.SafBridge {
    public static int openFd(java.lang.String);
}
