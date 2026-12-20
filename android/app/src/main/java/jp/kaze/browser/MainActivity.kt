package jp.kaze.browser

import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.material3.Surface
import androidx.compose.ui.Modifier
import jp.kaze.browser.ui.BrowserApp
import jp.kaze.browser.ui.HayateTheme

class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        setContent {
            HayateTheme(dark = true) {
                Surface(modifier = Modifier.fillMaxSize()) {
                    BrowserApp(initialUrl = intent?.data?.takeIf { it.scheme in setOf("https", "http") }?.toString())
                }
            }
        }
    }
}