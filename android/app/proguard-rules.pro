# Keep UniFFI / JNA bindings intact when shrinking is enabled.
-keep class org.soulbeet.core.** { *; }
-keep class org.soulbeet.corebindings.** { *; }
-keep class uniffi.** { *; }
-keep class com.sun.jna.** { *; }
-keep class * implements com.sun.jna.** { *; }
-keep class * extends com.sun.jna.Structure { *; }
-keep class * extends com.sun.jna.Structure$ByValue { *; }
-keep class * extends com.sun.jna.Structure$ByReference { *; }
-keep class * extends com.sun.jna.Union { *; }
-keep class * extends com.sun.jna.PointerType { *; }
-keep class * extends com.sun.jna.IntegerType { *; }
-keepclassmembers class * extends com.sun.jna.Structure { *; }
-keepclassmembers class * extends com.sun.jna.Structure$ByValue { *; }
-keepclassmembers class * extends com.sun.jna.Structure$ByReference { *; }
-keepclassmembers class * extends com.sun.jna.Union { *; }
-keepclassmembers class * extends com.sun.jna.PointerType { *; }
-keepclassmembers class * extends com.sun.jna.IntegerType { *; }
-keepclassmembers class * implements com.sun.jna.Callback { *; }
-keepclassmembers class * implements com.sun.jna.Library { *; }
-dontwarn com.sun.jna.**
-dontwarn java.awt.**
-dontwarn java.beans.**

# Keep OkHttp / Okio reflection & platform classes.
-keep class okhttp3.** { *; }
-keep interface okhttp3.** { *; }
-keep class okio.** { *; }
-dontwarn okhttp3.**
-dontwarn okio.**
-dontwarn org.conscrypt.**
-dontwarn org.bouncycastle.**
-dontwarn org.openjsse.**

# Keep Media3 / ExoPlayer / AndroidX Media classes and app media services.
-keep class androidx.media3.** { *; }
-keep interface androidx.media3.** { *; }
-keep class androidx.media.** { *; }
-keep interface androidx.media.** { *; }
-keep class org.soulbeet.media.** { *; }

# Keep Kotlinx Serialization / Coroutines metadata, enums, and service-loader entries.
-keepattributes *Annotation*, InnerClasses, Signature, EnclosingMethod, Exceptions, SourceFile, LineNumberTable
-keep,includedescriptorclasses class kotlinx.serialization.** { *; }
-keepclassmembers class kotlinx.serialization.json.** {
    *** Companion;
}
-keepclasseswithmembers class kotlinx.serialization.json.** {
    kotlinx.serialization.KSerializer serializer(...);
}
-keepclassmembers class * {
    @kotlinx.serialization.Serializable <fields>;
}
-keepclassmembers enum * {
    public static **[] values();
    public static ** valueOf(java.lang.String);
}
-keepnames class kotlinx.coroutines.internal.MainDispatcherFactory {}
-keepnames class kotlinx.coroutines.CoroutineExceptionHandler {}
-keepclassmembers class kotlinx.coroutines.** {
    volatile <fields>;
}
-dontwarn kotlinx.coroutines.**

# Keep AndroidX Room, WorkManager, FileProvider, and Jetpack Compose runtime/UI entrypoints.
-keep class * extends androidx.room.RoomDatabase
-keep @androidx.room.Entity class *
-keepclassmembers class * extends androidx.room.RoomDatabase {
    <init>(...);
}
-keep class * extends androidx.work.ListenableWorker { *; }
-keep class androidx.core.content.FileProvider { *; }
-keep class androidx.compose.runtime.ParcelableSnapshotMutableState { *; }
-keepclassmembers class * implements android.os.Parcelable {
    public static final android.os.Parcelable$Creator *;
}
-keep class org.soulbeet.app.MainActivity { *; }
-keep class org.soulbeet.app.SoulbeetApplication { *; }
-keep class org.soulbeet.app.MainViewModel { *; }
