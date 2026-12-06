package org.soulbeet.app

import android.content.Intent
import android.graphics.Color
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.viewModels
import org.soulbeet.app.ui.SoulbeetApp

/**
 * Single-activity edge-to-edge Jetpack Compose host for Soulbeet Android Mobile.
 */
class MainActivity : ComponentActivity() {

    private val viewModel: MainViewModel by viewModels()

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge(
            statusBarStyle = SystemBarStyle.dark(Color.TRANSPARENT),
            navigationBarStyle = SystemBarStyle.dark(Color.TRANSPARENT),
        )
        handleOidcIntent(intent)
        setContent {
            SoulbeetApp(viewModel = viewModel)
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        handleOidcIntent(intent)
    }

    override fun onStart() {
        super.onStart()
        viewModel.reconnectConnect()
    }

    private fun handleOidcIntent(intent: Intent?) {
        val data = intent?.data ?: return
        if (intent.action == Intent.ACTION_VIEW &&
            data.scheme == "soulbeet" &&
            data.host == "auth" &&
            data.path?.startsWith("/callback") == true
        ) {
            viewModel.handleOidcCallback(data)
            intent.data = null
        }
    }
}
