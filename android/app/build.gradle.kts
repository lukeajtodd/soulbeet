import org.gradle.api.GradleException

plugins {
    alias(libs.plugins.android.application)
    alias(libs.plugins.kotlin.android)
    alias(libs.plugins.kotlin.compose)
}

val soulbeetVersionName = System.getenv("SOULBEET_VERSION_NAME")
    ?.trim()
    ?.removePrefix("v")
    ?.takeIf { it.isNotBlank() }
    ?: "0.1.0"

val soulbeetVersionCode = System.getenv("HAWKZ_VERSION_CODE")
    ?.trim()
    ?.toIntOrNull()
    ?.takeIf { it >= 1 }
    ?: System.getenv("SOULBEET_VERSION_CODE")
        ?.trim()
        ?.toIntOrNull()
        ?.takeIf { it >= 1 }
    ?: 1

fun escapeBuildConfigString(value: String): String =
    value.replace("\\", "\\\\").replace("\"", "\\\"")

val defaultServerUrl = System.getenv("DEFAULT_SERVER_URL")?.trim().orEmpty()
val otaManifestUrl = System.getenv("OTA_MANIFEST_URL")?.trim().orEmpty()

val releaseKeystorePath = System.getenv("ANDROID_KEYSTORE_PATH")?.trim()?.takeIf { it.isNotBlank() }
val releaseKeystorePassword = System.getenv("ANDROID_KEYSTORE_PASSWORD")?.takeIf { it.isNotBlank() }
val releaseKeyAlias = System.getenv("ANDROID_KEY_ALIAS")?.trim()?.takeIf { it.isNotBlank() }
val releaseKeyPassword = System.getenv("ANDROID_KEY_PASSWORD")?.takeIf { it.isNotBlank() }

val signingVars = linkedMapOf(
    "ANDROID_KEYSTORE_PATH" to releaseKeystorePath,
    "ANDROID_KEYSTORE_PASSWORD" to releaseKeystorePassword,
    "ANDROID_KEY_ALIAS" to releaseKeyAlias,
    "ANDROID_KEY_PASSWORD" to releaseKeyPassword,
)
val hasReleaseSigning = if (signingVars.values.any { it != null }) {
    val missing = signingVars.filterValues { it == null }.keys
    if (missing.isNotEmpty()) {
        throw GradleException(
            "Incomplete Android release signing configuration; missing or blank env var(s): ${missing.joinToString(", ")}",
        )
    }
    val keystoreFile = file(releaseKeystorePath!!)
    if (!keystoreFile.isFile) {
        throw GradleException(
            "Android release keystore file does not exist: ${keystoreFile.path}",
        )
    }
    true
} else {
    false
}

val enableAbiSplits = providers.gradleProperty("splitApks")
    .map { it.toBoolean() }
    .getOrElse(
        gradle.startParameter.taskNames.any { it.contains("Release", ignoreCase = true) },
    )

android {
    namespace = "org.soulbeet.app"
    compileSdk = 36

    defaultConfig {
        applicationId = "soulbeet.insynia.fr"
        minSdk = 26
        targetSdk = 36
        versionCode = soulbeetVersionCode
        versionName = soulbeetVersionName

        buildConfigField("String", "DEFAULT_SERVER_URL", "\"${escapeBuildConfigString(defaultServerUrl)}\"")
        buildConfigField("String", "OTA_MANIFEST_URL", "\"${escapeBuildConfigString(otaManifestUrl)}\"")

        if (!enableAbiSplits) {
            ndk {
                abiFilters += listOf("arm64-v8a", "armeabi-v7a", "x86_64")
            }
        }

        vectorDrawables {
            useSupportLibrary = true
        }
    }

    if (hasReleaseSigning) {
        signingConfigs {
            create("release") {
                storeFile = file(releaseKeystorePath!!)
                storePassword = releaseKeystorePassword
                keyAlias = releaseKeyAlias
                keyPassword = releaseKeyPassword
            }
        }
    }

    splits {
        abi {
            isEnable = enableAbiSplits
            reset()
            include("arm64-v8a", "armeabi-v7a")
            isUniversalApk = false
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            if (hasReleaseSigning) {
                signingConfig = signingConfigs.getByName("release")
            }
            proguardFiles(
                getDefaultProguardFile("proguard-android-optimize.txt"),
                "proguard-rules.pro",
            )
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    kotlinOptions {
        jvmTarget = "17"
    }

    buildFeatures {
        compose = true
        buildConfig = true
    }

    packaging {
        resources {
            excludes += "/META-INF/{AL2.0,LGPL2.1}"
        }
    }

    testOptions {
        unitTests {
            isIncludeAndroidResources = true
            isReturnDefaultValues = true
        }
    }

    lint {
        abortOnError = true
        warningsAsErrors = false
    }
}

dependencies {
    implementation(project(":android-media"))
    implementation(project(":core-bindings"))

    implementation(libs.androidx.core.ktx)
    implementation(libs.kotlinx.coroutines.core)
    implementation(libs.kotlinx.coroutines.android)
    implementation(libs.kotlinx.coroutines.guava)

    implementation(platform(libs.androidx.compose.bom))
    implementation(libs.androidx.compose.ui)
    implementation(libs.androidx.compose.ui.graphics)
    implementation(libs.androidx.compose.ui.tooling.preview)
    implementation(libs.androidx.compose.foundation)
    implementation(libs.androidx.compose.material3)
    implementation(libs.androidx.compose.material.icons.extended)
    debugImplementation(libs.androidx.compose.ui.tooling)

    implementation(libs.androidx.activity.compose)
    implementation(libs.androidx.lifecycle.runtime.ktx)
    implementation(libs.androidx.lifecycle.runtime.compose)
    implementation(libs.androidx.lifecycle.viewmodel.compose)
    implementation(libs.androidx.datastore.preferences)
    implementation(libs.coil.compose)
    implementation(libs.okhttp)

    testImplementation(libs.jna)
    testImplementation(libs.junit4)
    testImplementation(libs.kotlinx.coroutines.test)
    testImplementation(libs.robolectric)
    testImplementation(libs.androidx.test.core)
}
