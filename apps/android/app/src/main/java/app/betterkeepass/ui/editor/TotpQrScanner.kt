package app.betterkeepass.ui.editor

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.compose.ui.window.DialogProperties
import androidx.compose.ui.window.SecureFlagPolicy
import androidx.lifecycle.compose.LifecycleResumeEffect
import app.betterkeepass.R
import com.google.zxing.BarcodeFormat
import com.journeyapps.barcodescanner.CameraPreview
import com.journeyapps.barcodescanner.DecoratedBarcodeView
import com.journeyapps.barcodescanner.DefaultDecoderFactory

@Composable
internal fun TotpQrScanner(
    onDismiss: () -> Unit,
    onScan: (String) -> Boolean,
) {
    val context = LocalContext.current
    val scan by rememberUpdatedState(onScan)
    val dismiss by rememberUpdatedState(onDismiss)
    var error by remember { mutableStateOf<Int?>(null) }

    AlertDialog(
        onDismissRequest = onDismiss,
        properties = DialogProperties(securePolicy = SecureFlagPolicy.SecureOn),
        title = { Text(stringResource(R.string.editor_totp_scan)) },
        text = {
            val scanError = error
            if (scanError != null) {
                Text(stringResource(scanError))
            } else {
                val scanner = remember(context) {
                    DecoratedBarcodeView(context).apply {
                        barcodeView.decoderFactory = DefaultDecoderFactory(listOf(BarcodeFormat.QR_CODE))
                        barcodeView.addStateListener(object : CameraPreview.StateListener {
                            override fun previewSized() = Unit
                            override fun previewStarted() = Unit
                            override fun previewStopped() = Unit
                            override fun cameraClosed() = Unit
                            override fun cameraError(exception: Exception) {
                                error = R.string.editor_totp_camera_error
                            }
                        })
                        setStatusText("")
                    }
                }
                Column {
                    AndroidView(
                        factory = { scanner },
                        modifier = Modifier.fillMaxWidth().height(280.dp),
                    )
                    LifecycleResumeEffect(scanner) {
                        scanner.decodeSingle { result ->
                            if (scan(result.text)) dismiss()
                            else error = R.string.editor_totp_invalid_qr
                        }
                        scanner.resume()
                        onPauseOrDispose {
                            scanner.barcodeView.stopDecoding()
                            scanner.pause()
                        }
                    }
                }
            }
        },
        confirmButton = {
            if (error != null) {
                TextButton(onClick = { error = null }) {
                    Text(stringResource(R.string.editor_totp_scan_retry))
                }
            }
        },
        dismissButton = {
            TextButton(onClick = onDismiss) {
                Text(stringResource(android.R.string.cancel))
            }
        },
    )
}
