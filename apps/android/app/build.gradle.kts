plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
    id("org.jetbrains.kotlin.plugin.compose")
}

android {
    namespace = "com.limes.android"
    compileSdk = 35

    defaultConfig {
        applicationId = "com.limes.android"
        minSdk = 26
        targetSdk = 35
        versionCode = 13
        versionName = "0.1.12"
    }

    val releaseKeystorePath = (project.findProperty("RETE_KEYSTORE_PATH") as String?)
        ?: System.getenv("RETE_KEYSTORE_PATH")
    val releaseKeystorePassword = (project.findProperty("RETE_KEYSTORE_PASSWORD") as String?)
        ?: System.getenv("RETE_KEYSTORE_PASSWORD")
    val releaseKeyAlias = (project.findProperty("RETE_KEY_ALIAS") as String?)
        ?: System.getenv("RETE_KEY_ALIAS")
    val releaseKeyPassword = (project.findProperty("RETE_KEY_PASSWORD") as String?)
        ?: System.getenv("RETE_KEY_PASSWORD")
    val hasReleaseSigning = !releaseKeystorePath.isNullOrBlank() &&
        file(releaseKeystorePath).isFile &&
        !releaseKeystorePassword.isNullOrBlank() &&
        !releaseKeyAlias.isNullOrBlank() &&
        !releaseKeyPassword.isNullOrBlank()

    signingConfigs {
        if (hasReleaseSigning) {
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
            isEnable = true
            reset()
            include("arm64-v8a", "x86_64")
            isUniversalApk = false
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(
                getDefaultProguardFile("proguard-android-optimize.txt"),
                "proguard-rules.pro"
            )
            if (hasReleaseSigning) {
                signingConfig = signingConfigs.getByName("release")
            }
        }
        debug {
            isMinifyEnabled = false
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
        jniLibs {
            useLegacyPackaging = false
        }
        resources {
            excludes += "/META-INF/{AL2.0,LGPL2.1}"
        }
    }
}

dependencies {
    // UniFFI Kotlin runtime dependency
    implementation("net.java.dev.jna:jna:5.14.0@aar")

    // Core AndroidX & Coroutines
    implementation("androidx.core:core-ktx:1.15.0")
    implementation("androidx.exifinterface:exifinterface:1.3.2")
    implementation("androidx.lifecycle:lifecycle-runtime-ktx:2.8.7")
    implementation("androidx.lifecycle:lifecycle-runtime-compose:2.8.7")
    implementation("androidx.activity:activity-compose:1.9.3")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.9.0")

    // Jetpack Compose Material 3 & Navigation
    val composeBom = platform("androidx.compose:compose-bom:2024.12.01")
    implementation(composeBom)
    implementation("androidx.compose.ui:ui")
    implementation("androidx.compose.ui:ui-graphics")
    implementation("androidx.compose.ui:ui-tooling-preview")
    implementation("androidx.compose.material3:material3")
    implementation("androidx.compose.material:material-icons-extended")
    implementation("androidx.navigation:navigation-compose:2.8.5")

    // 100% offline QR scanning (CameraX + pure-Java ZXing; zero Google Play / ML Kit dependency)
    val cameraXVersion = "1.4.1"
    implementation("androidx.camera:camera-core:$cameraXVersion")
    implementation("androidx.camera:camera-camera2:$cameraXVersion")
    implementation("androidx.camera:camera-lifecycle:$cameraXVersion")
    implementation("androidx.camera:camera-view:$cameraXVersion")
    implementation("com.google.zxing:core:3.5.3")

    // System biometric prompt (fingerprint / face unlock on top of lm-core PIN lock)
    implementation("androidx.biometric:biometric:1.1.0")
    // Explicit modern Fragment version (biometric 1.1.0 transitively pulls fragment 1.2.x, which
    // triggers InvalidFragmentVersionForActivityResult with registerForActivityResult).
    implementation("androidx.fragment:fragment-ktx:1.8.5")

    testImplementation("junit:junit:4.13.2")
    debugImplementation("androidx.compose.ui:ui-tooling")
}
