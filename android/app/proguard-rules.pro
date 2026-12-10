# Keep UniFFI / JNA bindings intact when shrinking is enabled.
-keep class org.soulbeet.core.** { *; }
-keep class uniffi.** { *; }
-keep class com.sun.jna.** { *; }
-keep class * implements com.sun.jna.** { *; }
-keepclassmembers class * extends com.sun.jna.Structure { *; }
-keepclassmembers class * extends com.sun.jna.Union { *; }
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

# Keep Media3 / ExoPlayer classes and app media services.
-keep class androidx.media3.** { *; }
-keep interface androidx.media3.** { *; }
-keep class org.soulbeet.media.** { *; }

# Keep Kotlinx Serialization / Coroutines metadata and service-loader entries.
-keepattributes *Annotation*, InnerClasses, Signature, EnclosingMethod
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
-keepnames class kotlinx.coroutines.internal.MainDispatcherFactory {}
-keepnames class kotlinx.coroutines.CoroutineExceptionHandler {}
-keepclassmembers class kotlinx.coroutines.** {
    volatile <fields>;
}
-dontwarn kotlinx.coroutines.**

# Keep AndroidX Room, FileProvider, and Jetpack Compose runtime/UI entrypoints.
-keep class * extends androidx.room.RoomDatabase
-keep @androidx.room.Entity class *
-keepclassmembers class * extends androidx.room.RoomDatabase {
    <init>(...);
}
-keep class androidx.core.content.FileProvider { *; }
-keep class androidx.compose.runtime.ParcelableSnapshotMutableState { *; }
-keepclassmembers class * implements android.os.Parcelable {
    public static final android.os.Parcelable$Creator *;
}
-keep class org.soulbeet.app.MainActivity { *; }
-keep class org.soulbeet.app.SoulbeetApplication { *; }
