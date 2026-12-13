package app.airhand.android.ui.files

import android.os.Bundle
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import app.airhand.android.AirhandApp
import app.airhand.android.R
import app.airhand.android.controller.FileSession
import app.airhand.android.controller.RemoteSession
import app.airhand.android.core.Code
import app.airhand.android.ui.AirhandActivity
import app.airhand.android.ui.ConfirmDialog
import app.airhand.android.ui.Messages
import app.airhand.android.ui.theme.AirhandTheme

/**
 * 无画面独立文件传输界面（入口一）：
 *
 * 返回键或顶栏返回会保留后台传输连接（调用 SAF `OpenDocumentTree` / `OpenMultipleDocuments` 进入 `onStop`
 * 时绝不断开会话）；只有用户点击顶栏「断开」并确认，或 `onDestroy` 时才释放无画面会话（配置变更不释放）。
 */
class FileManagerActivity : AirhandActivity() {
    private val app get() = AirhandApp.instance
    private var session: FileSession? = null

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val s = app.files.value
        if (s == null) {
            finish()
            return
        }
        session = s
        enableEdgeToEdge()
        setContent {
            AirhandTheme {
                FileManagerHost(
                    session = s,
                    onLeave = ::finish,
                    onDisconnect = {
                        app.endFiles(s)
                        finish()
                    },
                )
            }
        }
    }
}

@Composable
private fun FileManagerHost(
    session: FileSession,
    onLeave: () -> Unit,
    onDisconnect: () -> Unit,
) {
    val ctx = LocalContext.current
    val phase by session.phase.collectAsState()
    val name by session.hostName.collectAsState()
    val title = name.ifBlank { Code.format(session.code) }
    var confirmDisconnect by remember { mutableStateOf(false) }

    LaunchedEffect(phase) {
        if (phase is RemoteSession.Phase.Closed) onLeave()
    }

    Box(Modifier.fillMaxSize()) {
        FileManagerScreen(
            controller = session.manager,
            deviceTitle = title,
            onClose = onLeave,
            onDisconnect = { confirmDisconnect = true },
        )

        when (val p = phase) {
            is RemoteSession.Phase.Connecting -> {
                StatusOverlay(
                    text = stringResource(R.string.files_connecting, title),
                    spinning = true,
                    onClose = onDisconnect,
                )
            }
            is RemoteSession.Phase.Reconnecting -> {
                StatusOverlay(
                    text = stringResource(R.string.files_reconnecting),
                    spinning = true,
                    onClose = onDisconnect,
                )
            }
            is RemoteSession.Phase.WaitingHost -> {
                StatusOverlay(
                    text = stringResource(R.string.files_waiting_host),
                    spinning = true,
                    action = stringResource(R.string.retry),
                    onAction = { session.retryNow() },
                    onClose = onDisconnect,
                )
            }
            is RemoteSession.Phase.Ended -> {
                StatusOverlay(
                    text = stringResource(R.string.files_ended, Messages.problem(ctx, p.reason)),
                    spinning = false,
                    onClose = onDisconnect,
                )
            }
            is RemoteSession.Phase.Failed -> {
                StatusOverlay(
                    text = Messages.problem(ctx, p.reason),
                    spinning = false,
                    onClose = onDisconnect,
                )
            }
            RemoteSession.Phase.Live, RemoteSession.Phase.Closed -> {}
        }
    }

    if (confirmDisconnect) {
        ConfirmDialog(
            title = stringResource(R.string.files_close_title),
            text = stringResource(R.string.files_close_text, title),
            confirm = stringResource(R.string.files_close),
            destructive = true,
            onDismiss = { confirmDisconnect = false },
            onConfirm = {
                confirmDisconnect = false
                onDisconnect()
            },
        )
    }
}

@Composable
private fun StatusOverlay(
    text: String,
    spinning: Boolean,
    action: String? = null,
    onAction: (() -> Unit)? = null,
    onClose: () -> Unit,
) {
    Surface(
        Modifier.fillMaxSize(),
        color = MaterialTheme.colorScheme.scrim.copy(alpha = 0.65f),
    ) {
        Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
            Surface(
                shape = MaterialTheme.shapes.large,
                tonalElevation = 6.dp,
                modifier = Modifier.padding(24.dp),
            ) {
                Column(
                    Modifier.padding(24.dp),
                    horizontalAlignment = Alignment.CenterHorizontally,
                    verticalArrangement = Arrangement.Center,
                ) {
                    if (spinning) {
                        CircularProgressIndicator(Modifier.size(32.dp))
                        Spacer(Modifier.height(16.dp))
                    }
                    Text(text, style = MaterialTheme.typography.bodyLarge)
                    Spacer(Modifier.height(16.dp))
                    if (action != null && onAction != null) {
                        Button(onClick = onAction) { Text(action) }
                        Spacer(Modifier.height(8.dp))
                    }
                    TextButton(onClick = onClose) {
                        Text(stringResource(R.string.close))
                    }
                }
            }
        }
    }
}
