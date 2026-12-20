package jp.kaze.browser.ui

import android.content.Context
import androidx.compose.ui.graphics.toArgb
import android.text.InputType
import android.view.View
import android.view.ViewStructure
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputMethodManager
import android.view.autofill.AutofillManager
import android.widget.EditText
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.compose.ui.window.DialogProperties
import androidx.compose.ui.window.SecureFlagPolicy
import org.json.JSONObject

@Composable
internal fun PageForms(tab: Tab, state: BrowserState) {
    var picker by remember { mutableStateOf<Pair<Tab, JSONObject>?>(null) }
    val open = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        picker?.let { state.upload(it.first, it.second, uri) }
        picker = null
    }
    val field = tab.field ?: return
    val dismiss = { tab.field = null }
    when {
        field.has("upload") -> LaunchedEffect(field) {
            if (picker == null) {
                picker = tab to field
                open.launch(arrayOf("*/*"))
            }
        }
        field.has("options") -> {
            val options = field.getJSONArray("options")
            val multiple = field.optBoolean("multiple")
            val selected = remember(field) {
                mutableStateListOf<Int>().apply {
                    repeat(options.length()) { if (options.getJSONObject(it).optBoolean("selected")) add(it) }
                }
            }
            AlertDialog(onDismissRequest = dismiss, title = { Text("項目を選択") },
                text = {
                    LazyColumn(Modifier.heightIn(max = 400.dp)) {
                        items(options.length()) { index ->
                            val row = options.getJSONObject(index)
                            val enabled = !row.optBoolean("disabled")
                            Row(Modifier.fillMaxWidth().clickable(enabled) {
                                if (!multiple) state.choose(listOf(index))
                                else if (!selected.remove(index)) selected.add(index)
                            }.padding(vertical = 12.dp), verticalAlignment = Alignment.CenterVertically) {
                                if (multiple) Checkbox(index in selected, null, enabled = enabled)
                                else RadioButton(index in selected, null, enabled = enabled)
                                Text(row.getString("text"), Modifier.padding(start = 10.dp))
                            }
                        }
                    }
                },
                confirmButton = {
                    if (multiple) TextButton(onClick = { state.choose(selected.toList()) }) { Text("決定") }
                },
                dismissButton = { TextButton(onClick = dismiss) { Text("キャンセル") } })
        }
        else -> {
            val password = field.optBoolean("password")
            val origin = autofillOrigin(tab.url)
            var input by remember(field) { mutableStateOf<WebInput?>(null) }
            fun accept(submit: Boolean) {
                val edit = input ?: return
                if (edit.autofillHints != null) edit.context.getSystemService(AutofillManager::class.java)?.commit()
                state.edit(edit.text.toString(), submit)
            }
            AlertDialog(onDismissRequest = dismiss,
                properties = DialogProperties(securePolicy = if (password) SecureFlagPolicy.SecureOn else SecureFlagPolicy.Inherit),
                title = { Text(if (password) "パスワードの入力" else "ページへの入力") },
                text = {
                    Column {
                        Text(origin ?: tab.url.substringBefore('?').take(120), style = MaterialTheme.typography.bodySmall)
                        val ink = MaterialTheme.colorScheme.onSurface.toArgb()
                        AndroidView(factory = { context ->
                            WebInput(context, origin, field).also { editor ->
                                input = editor
                                editor.setOnEditorActionListener { _, action, _ ->
                                    if (action == EditorInfo.IME_ACTION_DONE || action == EditorInfo.IME_ACTION_SEARCH) {
                                        accept(action == EditorInfo.IME_ACTION_SEARCH)
                                        true
                                    } else false
                                }
                            }
                        }, update = { it.setTextColor(ink) }, modifier = Modifier.fillMaxWidth())
                    }
                },
                confirmButton = { TextButton(onClick = { accept(false) }) { Text("入力") } },
                dismissButton = { TextButton(onClick = { accept(true) }) { Text("入力して送信") } })
        }
    }
}

/** Expose the site's origin to Android Autofill. No local credential database. */
@android.annotation.SuppressLint("ViewConstructor") // Requires the specific page and field.
private class WebInput(context: Context, private val origin: String?, field: JSONObject) : EditText(context) {
    init {
        isSaveEnabled = false
        val password = field.optBoolean("password")
        val kind = field.optString("inputType")
        val autocomplete = field.optString("autocomplete").lowercase().substringAfterLast(' ')
        setSingleLine(!field.optBoolean("multiline"))
        inputType = when {
            password -> InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_PASSWORD
            field.optBoolean("multiline") -> InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_MULTI_LINE
            kind == "email" -> InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_EMAIL_ADDRESS
            kind == "url" -> InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_URI
            kind == "tel" -> InputType.TYPE_CLASS_PHONE
            kind == "number" -> InputType.TYPE_CLASS_NUMBER or InputType.TYPE_NUMBER_FLAG_SIGNED or InputType.TYPE_NUMBER_FLAG_DECIMAL
            else -> InputType.TYPE_CLASS_TEXT
        }
        val hint = when {
            origin == null || autocomplete == "off" -> null
            password && autocomplete == "new-password" -> "newPassword"
            password -> View.AUTOFILL_HINT_PASSWORD
            autocomplete == "username" -> View.AUTOFILL_HINT_USERNAME
            kind == "email" || autocomplete == "email" -> View.AUTOFILL_HINT_EMAIL_ADDRESS
            else -> null
        }
        if (hint == null) importantForAutofill = View.IMPORTANT_FOR_AUTOFILL_NO
        else {
            importantForAutofill = View.IMPORTANT_FOR_AUTOFILL_YES
            setAutofillHints(hint)
        }
        isFocusableInTouchMode = true
        if (!field.optBoolean("multiline")) {
            imeOptions = if (kind == "search") EditorInfo.IME_ACTION_SEARCH else EditorInfo.IME_ACTION_DONE
        } else maxLines = 6
        setText(field.optString("field"))
        setSelection(text.length)
    }

    private var initialFocus = true
    override fun onWindowFocusChanged(hasWindowFocus: Boolean) {
        super.onWindowFocusChanged(hasWindowFocus)
        if (initialFocus && hasWindowFocus) {
            initialFocus = false
            requestFocus()
            post {
                if (isAttachedToWindow && isFocused)
                    context.getSystemService(InputMethodManager::class.java)?.showSoftInput(this, 0)
            }
        }
    }

    override fun onProvideAutofillStructure(structure: ViewStructure, flags: Int) {
        super.onProvideAutofillStructure(structure, flags)
        origin?.let { structure.setWebDomain(it) }
        structure.setDataIsSensitive(true)
    }
}
