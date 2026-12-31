import java.io.File
import java.io.FileInputStream
import java.util.Properties
import org.gradle.api.GradleException

plugins {
    id("com.android.application")
    id("dev.flutter.flutter-gradle-plugin")
}

val keyPropertiesFile = rootProject.file("key.properties")
var releaseStoreFile: File? = null
var releaseStorePassword: String? = null
var releaseKeyAlias: String? = null
var releaseKeyPassword: String? = null
var hasReleaseSigning = false

fun resolveKeystoreFile(pathValue: String): File {
    val candidate = File(pathValue)
    return if (candidate.isAbsolute) candidate else File(rootProject.projectDir, pathValue)
}

if (keyPropertiesFile.exists()) {
    val keyProps = Properties()
    FileInputStream(keyPropertiesFile).use { stream -> keyProps.load(stream) }

    val storeFileValue = keyProps.getProperty("storeFile")?.trim()?.takeIf { it.isNotEmpty() }
    val storePasswordValue = keyProps.getProperty("storePassword")?.trim()?.takeIf { it.isNotEmpty() }
    val keyAliasValue = keyProps.getProperty("keyAlias")?.trim()?.takeIf { it.isNotEmpty() }
    val keyPasswordValue = keyProps.getProperty("keyPassword")?.trim()?.takeIf { it.isNotEmpty() }

    val missingKeys = mutableListOf<String>()
    if (storeFileValue == null) missingKeys.add("storeFile")
    if (storePasswordValue == null) missingKeys.add("storePassword")
    if (keyAliasValue == null) missingKeys.add("keyAlias")
    if (keyPasswordValue == null) missingKeys.add("keyPassword")

    if (missingKeys.isNotEmpty()) {
        throw GradleException(
            "Incomplete release signing configuration in app/android/key.properties. " +
                "Missing keys: ${missingKeys.joinToString(", ")}."
        )
    }

    val resolvedKeystore = resolveKeystoreFile(storeFileValue!!)
    if (!resolvedKeystore.isFile) {
        throw GradleException(
            "Release keystore file not found at path specified in app/android/key.properties: " +
                resolvedKeystore.path
        )
    }

    releaseStoreFile = resolvedKeystore
    releaseStorePassword = storePasswordValue
    releaseKeyAlias = keyAliasValue
    releaseKeyPassword = keyPasswordValue
    hasReleaseSigning = true
} else {
    val envStorePath = System.getenv("ANDROID_KEYSTORE_PATH")?.trim()?.takeIf { it.isNotEmpty() }
    val envStorePassword = System.getenv("ANDROID_KEYSTORE_PASSWORD")?.trim()?.takeIf { it.isNotEmpty() }
    val envKeyAlias = System.getenv("ANDROID_KEY_ALIAS")?.trim()?.takeIf { it.isNotEmpty() }
    val envKeyPassword = System.getenv("ANDROID_KEY_PASSWORD")?.trim()?.takeIf { it.isNotEmpty() }

    val hasAnyEnv = listOf(envStorePath, envStorePassword, envKeyAlias, envKeyPassword).any { it != null }
    if (hasAnyEnv) {
        val missingEnv = mutableListOf<String>()
        if (envStorePath == null) missingEnv.add("ANDROID_KEYSTORE_PATH")
        if (envStorePassword == null) missingEnv.add("ANDROID_KEYSTORE_PASSWORD")
        if (envKeyAlias == null) missingEnv.add("ANDROID_KEY_ALIAS")
        if (envKeyPassword == null) missingEnv.add("ANDROID_KEY_PASSWORD")

        if (missingEnv.isNotEmpty()) {
            throw GradleException(
                "Incomplete release signing configuration in environment variables. " +
                    "Missing: ${missingEnv.joinToString(", ")}."
            )
        }

        val resolvedKeystore = resolveKeystoreFile(envStorePath!!)
        if (!resolvedKeystore.isFile) {
            throw GradleException(
                "Release keystore file not found at ANDROID_KEYSTORE_PATH: ${resolvedKeystore.path}"
            )
        }

        releaseStoreFile = resolvedKeystore
        releaseStorePassword = envStorePassword
        releaseKeyAlias = envKeyAlias
        releaseKeyPassword = envKeyPassword
        hasReleaseSigning = true
    }
}

val isCi = System.getenv("CI") == "true"
val isReleaseTaskRequested = gradle.startParameter.taskNames.any {
    it.contains("Release", ignoreCase = true)
}

if (!hasReleaseSigning && isCi && isReleaseTaskRequested) {
    throw GradleException(
        "Release signing credentials are required in CI for release builds. " +
            "Set ANDROID_KEYSTORE_PATH, ANDROID_KEYSTORE_PASSWORD, " +
            "ANDROID_KEY_ALIAS, and ANDROID_KEY_PASSWORD."
    )
}

android {
    namespace = "com.flumusic.app"
    compileSdk = 35

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    defaultConfig {
        applicationId = "com.flumusic.app"
        minSdk = 29
        targetSdk = 35
        versionCode = flutter.versionCode
        versionName = flutter.versionName
    }

    if (hasReleaseSigning) {
        signingConfigs {
            create("release") {
                storeFile = releaseStoreFile
                storePassword = releaseStorePassword
                keyAlias = releaseKeyAlias
                keyPassword = releaseKeyPassword
            }
        }
    }

    buildTypes {
        release {
            if (hasReleaseSigning) {
                signingConfig = signingConfigs.getByName("release")
            } else {
                if (!isCi) {
                    println("[Flumusic] Release signing not configured; falling back to debug keystore for local build.")
                }
                signingConfig = signingConfigs.getByName("debug")
            }
        }
    }
}

tasks.configureEach {
    if (name == "assembleRelease" || name == "bundleRelease") {
        doFirst {
            if (!hasReleaseSigning && isCi) {
                throw GradleException(
                    "Release signing credentials are required in CI for $name. " +
                        "Set ANDROID_KEYSTORE_PATH, ANDROID_KEYSTORE_PASSWORD, " +
                        "ANDROID_KEY_ALIAS, and ANDROID_KEY_PASSWORD."
                )
            }
        }
    }
}

kotlin {
    compilerOptions {
        jvmTarget = org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17
    }
}

flutter {
    source = "../.."
}

dependencies {
    implementation("androidx.core:core-ktx:1.15.0")
    implementation("androidx.media:media:1.7.0")
    implementation("androidx.media3:media3-exoplayer:1.5.1")
    implementation("androidx.media3:media3-exoplayer-hls:1.5.1")
    implementation("androidx.media3:media3-datasource-okhttp:1.5.1")
    implementation("androidx.media3:media3-session:1.5.1")
    implementation("com.squareup.okhttp3:okhttp:4.12.0")
}
