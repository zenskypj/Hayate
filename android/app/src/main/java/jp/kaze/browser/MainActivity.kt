package jp.kaze.browser

import android.os.Bundle
import android.content.Intent
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.flow.receiveAsFlow
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import jp.kaze.browser.ui.BrowserApp

class MainActivity : ComponentActivity() {
    private val links = Channel<String>(Channel.BUFFERED)
    private val incoming = links.receiveAsFlow()

    private fun Intent.webLink(): String? = data?.takeIf {
        action == Intent.ACTION_VIEW && it.scheme in setOf("https", "http") && !it.host.isNullOrEmpty()
    }?.toString()

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        intent.webLink()?.let { links.trySend(it) }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        setContent {
            BrowserApp(initialUrl = intent?.webLink(), incoming = incoming)
        }
    }
}
