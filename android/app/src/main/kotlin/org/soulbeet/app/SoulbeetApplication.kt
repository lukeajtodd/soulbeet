package org.soulbeet.app

import android.app.Application
import android.util.Log
import kotlinx.coroutines.CoroutineExceptionHandler
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch
import org.soulbeet.app.data.AppPreferencesStore
import org.soulbeet.corebindings.SoulbeetCoreProvider
import org.soulbeet.media.SoulbeetMediaRepository
import org.soulbeet.media.SoulbeetWorkScheduler

/**
 * Application entry point wiring the single shared [SoulbeetCoreProvider] instance, Media3
 * repository preferences, application-scoped IO work, and periodic WorkManager sync across the
 * Compose phone UI, Android Auto, and background sync workers.
 */
class SoulbeetApplication : Application() {

    private val appExceptionHandler = CoroutineExceptionHandler { _, throwable ->
        Log.e("SoulbeetApplication", "Uncaught background coroutine exception", throwable)
    }

    /**
     * Process-wide IO scope surviving individual Activity/ViewModel lifecycles so deferred outbox
     * commits (e.g. 5-second Undo flushes) never leak ad-hoc scopes or cancel mid-write.
     */
    val appScope: CoroutineScope = CoroutineScope(SupervisorJob() + Dispatchers.IO + appExceptionHandler)

    lateinit var preferencesStore: AppPreferencesStore
        private set

    override fun onCreate() {
        super.onCreate()
        preferencesStore = AppPreferencesStore(this)

        SoulbeetCoreProvider.registerInitializer {
            initializeCoreFromPreferences()
        }

        appScope.launch {
            SoulbeetCoreProvider.awaitOrNull()
        }
    }

    private suspend fun initializeCoreFromPreferences() = runCatching {
        val snapshot = preferencesStore.getSnapshot()
        SoulbeetMediaRepository.shared.setOfflineOnly(snapshot.offlineOnly)
        SoulbeetMediaRepository.shared.setLibrarySecondaryAction(snapshot.librarySecondaryAction)
        SoulbeetMediaRepository.shared.setAudioQualityProfile(snapshot.toQualityProfile())
        SoulbeetMediaRepository.shared.setSoulbeetAuthHeaders(
            org.soulbeet.app.data.SoulbeetApiClient.buildAuthHeadersMap(snapshot),
        )

        if (!snapshot.isConfigured) {
            SoulbeetCoreProvider.markUnconfigured()
            return@runCatching null
        }

        val config = snapshot.toFfiClientConfig(this)
        val client = SoulbeetCoreProvider.open(config)
        client.setOfflineOnly(snapshot.offlineOnly)

        runCatching {
            SoulbeetWorkScheduler.schedulePeriodicSync(
                context = this,
                qualityProfile = snapshot.qualityProfileKey,
            )
        }
        client
    }.getOrNull()
}
