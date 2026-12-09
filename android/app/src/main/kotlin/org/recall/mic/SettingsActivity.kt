package org.recall.mic

import android.Manifest
import android.content.pm.PackageManager
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.unit.dp
import androidx.core.content.ContextCompat
import androidx.lifecycle.compose.collectAsStateWithLifecycle

/**
 * The hosts, tokens and device id, set once per phone. Saved as typed: no Save button,
 * so nothing is left half-applied.
 */
class SettingsActivity : ComponentActivity() {
    /** On only with the phone permission, which is asked for when it is switched on. */
    private val recordCalls = mutableStateOf(false)

    private val askPhoneState =
        registerForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
            setRecordCalls(granted)
        }

    private fun setRecordCalls(on: Boolean) {
        Prefs.saveRecordCalls(this, on)
        recordCalls.value = on
    }

    private fun mayReadPhoneState() =
        ContextCompat.checkSelfPermission(this, Manifest.permission.READ_PHONE_STATE) ==
            PackageManager.PERMISSION_GRANTED

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        recordCalls.value = Prefs.recordCalls(this) && mayReadPhoneState()
        setContent {
            RecallMicTheme {
                SettingsScreen(
                    initialHost = Prefs.host(this),
                    initialControlHost = Prefs.controlHost(this),
                    initialDeviceToken = Prefs.deviceToken(this),
                    initialIngestToken = Prefs.ingestToken(this),
                    deviceId = Prefs.deviceId(this),
                    onHostChanged = { Prefs.save(this, it, Prefs.enabled(this)) },
                    onControlHostChanged = { Prefs.saveControlHost(this, it) },
                    onDeviceTokenChanged = { Prefs.saveDeviceToken(this, it) },
                    onIngestTokenChanged = { Prefs.saveIngestToken(this, it) },
                    recordCalls = recordCalls.value,
                    onRecordCallsChanged = { on ->
                        if (on && !mayReadPhoneState()) {
                            askPhoneState.launch(Manifest.permission.READ_PHONE_STATE)
                        } else {
                            setRecordCalls(on)
                        }
                    },
                    onBack = { finish() },
                )
            }
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun SettingsScreen(
    initialHost: String,
    initialControlHost: String,
    initialDeviceToken: String,
    initialIngestToken: String,
    deviceId: String,
    onHostChanged: (String) -> Unit,
    onControlHostChanged: (String) -> Unit,
    onDeviceTokenChanged: (String) -> Unit,
    onIngestTokenChanged: (String) -> Unit,
    recordCalls: Boolean,
    onRecordCallsChanged: (Boolean) -> Unit,
    onBack: () -> Unit,
) {
    var host by remember { mutableStateOf(initialHost) }
    var controlHost by remember { mutableStateOf(initialControlHost) }
    var deviceToken by remember { mutableStateOf(initialDeviceToken) }
    var ingestToken by remember { mutableStateOf(initialIngestToken) }
    val running by MicState.running.collectAsStateWithLifecycle()

    Scaffold(
        topBar = {
            TopAppBar(
                title = { Text("Settings") },
                navigationIcon = {
                    IconButton(onClick = onBack) {
                        Icon(painterResource(R.drawable.ic_back), contentDescription = "Back")
                    }
                },
            )
        },
    ) { inner ->
        Column(
            Modifier
                .padding(inner)
                .fillMaxSize()
                .verticalScroll(rememberScrollState())
                .padding(20.dp),
            verticalArrangement = Arrangement.spacedBy(16.dp),
        ) {
            OutlinedTextField(
                value = host,
                onValueChange = {
                    host = it.trim()
                    onHostChanged(host)
                },
                label = { Text("recorder host (stream)") },
                placeholder = { Text("192.168.1.81") },
                singleLine = true,
                // The service keeps the host it started with.
                enabled = !running,
                modifier = Modifier.fillMaxWidth(),
            )
            Text(
                if (running) {
                    "Stop the stream to change this."
                } else {
                    "Where the live microphone stream goes: the recorder on the home LAN. " +
                        "Leave it empty and this phone records on its own and uploads to recall."
                },
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )

            OutlinedTextField(
                value = controlHost,
                onValueChange = {
                    controlHost = it.trim()
                    onControlHostChanged(controlHost)
                },
                label = { Text("control host (Isis)") },
                placeholder = { Text(Prefs.DEFAULT_CONTROL_HOST) },
                singleLine = true,
                modifier = Modifier.fillMaxWidth(),
            )
            Text(
                "The recall web API: the pause controls, the device list, and where " +
                    "meeting recordings are uploaded.",
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )

            OutlinedTextField(
                value = deviceToken,
                onValueChange = {
                    deviceToken = it.trim()
                    onDeviceTokenChanged(deviceToken)
                },
                label = { Text("upload token") },
                singleLine = true,
                modifier = Modifier.fillMaxWidth(),
            )
            Text(
                "Isis requires a sign-in, and a phone can't do one — this is what lets " +
                    "uploads through. Leave it empty for a host with no sign-in. Uploads " +
                    "fail with 401 if it is wrong.",
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )

            OutlinedTextField(
                value = ingestToken,
                onValueChange = {
                    ingestToken = it.trim()
                    onIngestTokenChanged(ingestToken)
                },
                label = { Text("segment token") },
                singleLine = true,
                modifier = Modifier.fillMaxWidth(),
            )
            Text(
                "This phone's own token: it delivers its recordings and tells recall whose " +
                    "phone this is, for the recording window and the devices list. " +
                    "Write-only and pinned to this device. Empty sends none.",
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )

            Row(verticalAlignment = Alignment.CenterVertically) {
                Text("Record phone calls at home", Modifier.weight(1f))
                Switch(checked = recordCalls, onCheckedChange = onRecordCallsChanged)
            }
            Text(
                "A phone call answered or made here, at home, starts recording the room " +
                    "and its end stops it, unless you changed the recording meanwhile. " +
                    "This phone's own microphone is the call's, so the other recorders " +
                    "hear your side; the caller only on speaker. App calls are not included.",
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )

            Text(
                "This device: $deviceId",
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
}
