package jp.kaze.browser.ui

import android.widget.MediaController
import android.widget.VideoView
import androidx.compose.foundation.layout.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.compose.ui.window.Dialog
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleEventEffect
import java.io.File

/** The player only sees an app-private file fetched by Hayate. */
@Composable
internal fun MediaPlayerDialog(file: File, close: () -> Unit) {
    var view by remember(file) { mutableStateOf<VideoView?>(null) }
    var failed by remember(file) { mutableStateOf(false) }
    DisposableEffect(file) {
        onDispose {
            view?.stopPlayback()
            file.delete()
        }
    }
    LifecycleEventEffect(Lifecycle.Event.ON_PAUSE) { view?.pause() }
    Dialog(onDismissRequest = close) {
        Surface(shape = MaterialTheme.shapes.large) {
            Column(Modifier.fillMaxWidth().padding(12.dp)) {
                if (failed) Text("この端末では再生できない形式です。")
                else AndroidView(
                    modifier = Modifier.fillMaxWidth().aspectRatio(16f / 9f),
                    factory = { context ->
                        VideoView(context).apply {
                            view = this
                            val controls = MediaController(context)
                            setMediaController(controls)
                            setOnErrorListener { _, _, _ -> failed = true; true }
                            setOnPreparedListener {
                                start()
                                controls.show(3000)
                            }
                            setVideoPath(file.absolutePath)
                        }
                    }
                )
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
                    if (!failed) {
                        TextButton(onClick = { view?.start() }) { Text("再生") }
                        TextButton(onClick = { view?.pause() }) { Text("一時停止") }
                    }
                    TextButton(onClick = close) { Text("閉じる") }
                }
            }
        }
    }
}
