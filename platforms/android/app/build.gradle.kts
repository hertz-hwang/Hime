plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
    id("org.jetbrains.kotlin.plugin.compose")
}

kotlin {
    compilerOptions {
        jvmTarget.set(org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17)
    }
}

android {
    namespace = "com.hime.ime"
    compileSdk = 35

    defaultConfig {
        applicationId = "com.hime.ime"
        minSdk = 26
        targetSdk = 35
        versionCode = 1
        versionName = "0.1.0"

        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"

        val configuredAbis = (project.findProperty("himeAbis") as? String)
            ?.split(",")
            ?.map { it.trim() }
            ?.filter { it.isNotEmpty() }
            ?: listOf("arm64-v8a", "x86_64")
        ndk {
            abiFilters += configuredAbis
        }
    }

    val releaseStorePath = System.getenv("HIME_KEYSTORE_PATH")?.takeIf { it.isNotBlank() }
        ?: (project.findProperty("himeKeystorePath") as? String)?.takeIf { it.isNotBlank() }
    val releaseSignWithDebug = (project.findProperty("himeReleaseSignWithDebug") as? String) == "true" ||
        System.getenv("HIME_RELEASE_SIGN_WITH_DEBUG") == "1"

    if (releaseStorePath != null) {
        val expandedStorePath = if (releaseStorePath.startsWith("~/")) {
            System.getProperty("user.home") + releaseStorePath.removePrefix("~")
        } else {
            releaseStorePath
        }
        val resolvedStorePassword = System.getenv("HIME_KEYSTORE_PASSWORD")?.takeIf { it.isNotEmpty() }
            ?: (project.findProperty("himeKeystorePassword") as? String)?.takeIf { it.isNotEmpty() }
            ?: ""
        val resolvedKeyAlias = System.getenv("HIME_KEY_ALIAS")?.takeIf { it.isNotBlank() }
            ?: (project.findProperty("himeKeyAlias") as? String)?.takeIf { it.isNotBlank() }
            ?: ""
        val resolvedKeyPassword = System.getenv("HIME_KEY_PASSWORD")?.takeIf { it.isNotEmpty() }
            ?: (project.findProperty("himeKeyPassword") as? String)?.takeIf { it.isNotEmpty() }
            ?: resolvedStorePassword

        signingConfigs {
            create("release") {
                storeFile = file(expandedStorePath)
                storePassword = resolvedStorePassword
                keyAlias = resolvedKeyAlias
                keyPassword = resolvedKeyPassword
            }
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
            if (!releaseStorePath.isNullOrBlank()) {
                signingConfig = signingConfigs.getByName("release")
            } else if (releaseSignWithDebug) {
                signingConfig = signingConfigs.getByName("debug")
            }
        }
        debug {
            applicationIdSuffix = ""
            isMinifyEnabled = false
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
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
}

dependencies {
    implementation("androidx.core:core-ktx:1.15.0")
    implementation("androidx.lifecycle:lifecycle-runtime-ktx:2.8.7")
    implementation("androidx.activity:activity-compose:1.9.3")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.9.0")

    val composeBom = platform("androidx.compose:compose-bom:2024.10.01")
    implementation(composeBom)
    implementation("androidx.compose.ui:ui")
    implementation("androidx.compose.ui:ui-graphics")
    implementation("androidx.compose.ui:ui-tooling-preview")
    implementation("androidx.compose.material3:material3")
    implementation("androidx.compose.material:material-icons-extended")

    debugImplementation("androidx.compose.ui:ui-tooling")

    testImplementation("junit:junit:4.13.2")
    testImplementation("org.json:json:20240303")
}
