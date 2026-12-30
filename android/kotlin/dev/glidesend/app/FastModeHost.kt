package dev.glidesend.app

import android.Manifest
import android.annotation.SuppressLint
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.PackageManager
import android.net.wifi.WifiManager
import android.net.wifi.p2p.WifiP2pConfig
import android.net.wifi.p2p.WifiP2pGroup
import android.net.wifi.p2p.WifiP2pInfo
import android.net.wifi.p2p.WifiP2pManager
import android.os.Build
import android.util.Log
import androidx.activity.ComponentActivity
import androidx.activity.result.ActivityResultLauncher
import androidx.activity.result.contract.ActivityResultContracts
import org.json.JSONObject

/**
 * Fast Mode on the phone: hosts a Wi-Fi Direct group, the phone's own Wi-Fi network, for the
 * other device to join (like SHAREit), or joins another phone's group from the name and password
 * its code holds. This class only calls `WifiP2pManager` and reports each answer to Rust as a
 * small JSON event. The Rust side (`fastmode.rs`) picks the network name, the password and the
 * band, reads the scanned code, retries, and decides what happens next.
 *
 * Kotlin is needed here only because Android delivers these answers to Java listeners and the
 * permission prompt to an activity-result callback. Every method runs on the main thread.
 */
class FastModeHost(private val activity: ComponentActivity) {

    private val manager: WifiP2pManager? =
        activity.getSystemService(Context.WIFI_P2P_SERVICE) as WifiP2pManager?
    private var channel: WifiP2pManager.Channel? = null
    private var listening = false

    /** What to do once the user allows the permission, and the event to report if they do not. */
    private var waiting: (() -> Unit)? = null
    private var deniedEvent = "denied"

    /** Counts joins and leaves, so that a join left while Android was still busy goes no further. */
    private var joinTurn = 0

    private val askPermission: ActivityResultLauncher<Array<String>> =
        activity.registerForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) { answers ->
            val next = waiting ?: return@registerForActivityResult
            waiting = null
            if (answers[neededPermission()] == true) next() else report(deniedEvent)
        }

    private fun hasPermission(): Boolean =
        activity.checkSelfPermission(neededPermission()) == PackageManager.PERMISSION_GRANTED

    private fun askThen(denied: String, next: () -> Unit) {
        waiting = next
        deniedEvent = denied
        try {
            askPermission.launch(permissionsToAsk())
        } catch (e: IllegalStateException) {
            // The screen is gone (swiped out of Recents while a transfer runs): nobody to ask.
            Log.w(TAG, "Could not ask for the Fast Mode permission", e)
            waiting = null
            report(denied)
        }
    }

    private val changes = object : BroadcastReceiver() {
        override fun onReceive(context: Context, intent: Intent) {
            when (intent.action) {
                WifiP2pManager.WIFI_P2P_STATE_CHANGED_ACTION -> {
                    val state = intent.getIntExtra(WifiP2pManager.EXTRA_WIFI_STATE, -1)
                    if (state == WifiP2pManager.WIFI_P2P_STATE_DISABLED) report("p2p_off")
                }
                // A device joined or left the group: Rust asks for the group again.
                WifiP2pManager.WIFI_P2P_CONNECTION_CHANGED_ACTION -> report("changed")
            }
        }
    }

    /** The frequency of the Wi-Fi network this device is connected to, in MHz, or 0. */
    fun wifiFrequency(): Int {
        val wifi = activity.applicationContext.getSystemService(Context.WIFI_SERVICE) as WifiManager
        @Suppress("DEPRECATION") // Still answered; the frequency is not location-sensitive.
        val frequency = wifi.connectionInfo?.frequency ?: -1
        return if (wifi.isWifiEnabled && frequency > 0) frequency else 0
    }

    /** Creates the group. [band] is a frequency in MHz ("5180"), "5" for any 5 GHz channel, or
     *  "auto". Android 10 and later use [name] and [passphrase]; older versions choose their
     *  own, which [queryGroup] then reports. */
    fun create(name: String, passphrase: String, band: String) {
        val mgr = manager
        if (mgr == null || !activity.packageManager.hasSystemFeature(PackageManager.FEATURE_WIFI_DIRECT)) {
            report("unsupported")
            return
        }
        if (!hasPermission()) {
            askThen("denied") { create(name, passphrase, band) }
            return
        }
        val wifi = activity.applicationContext.getSystemService(Context.WIFI_SERVICE) as WifiManager
        if (!wifi.isWifiEnabled) {
            report("wifi_off")
            return
        }
        val ch = channel(mgr)
        listen()
        // A group left from an earlier run makes createGroup fail as busy: remove it first.
        mgr.removeGroup(ch, object : WifiP2pManager.ActionListener {
            override fun onSuccess() = createNow(mgr, ch, name, passphrase, band)
            override fun onFailure(reason: Int) = createNow(mgr, ch, name, passphrase, band)
        })
    }

    @SuppressLint("MissingPermission") // create() checked it.
    private fun createNow(
        mgr: WifiP2pManager,
        ch: WifiP2pManager.Channel,
        name: String,
        passphrase: String,
        band: String
    ) {
        val answer = object : WifiP2pManager.ActionListener {
            override fun onSuccess() = report("created")
            override fun onFailure(reason: Int) = report("failed", reason)
        }
        try {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                val builder = WifiP2pConfig.Builder()
                    .setNetworkName(name)
                    .setPassphrase(passphrase)
                    .enablePersistentMode(false)
                val frequency = band.toIntOrNull()
                when {
                    frequency != null -> builder.setGroupOperatingFrequency(frequency)
                    band == "5" -> builder.setGroupOperatingBand(WifiP2pConfig.GROUP_OWNER_BAND_5GHZ)
                    else -> builder.setGroupOperatingBand(WifiP2pConfig.GROUP_OWNER_BAND_AUTO)
                }
                val config = builder.build()
                mgr.createGroup(ch, config, answer)
            } else {
                mgr.createGroup(ch, answer)
            }
        } catch (e: RuntimeException) {
            // SecurityException (permission withdrawn) or IllegalArgumentException (bad config).
            Log.w(TAG, "createGroup failed", e)
            report("failed", -1)
        }
    }

    private fun channel(mgr: WifiP2pManager): WifiP2pManager.Channel =
        channel ?: mgr.initialize(activity.applicationContext, activity.mainLooper) {
            channel = null
            report("p2p_off")
        }.also { channel = it }

    /** Reports the group's name, password, frequency and number of joined devices. Also asked
     *  at launch, so that a group left open when the app was closed can be removed. */
    @SuppressLint("MissingPermission") // Checked just below.
    fun queryGroup() {
        val mgr = manager
        if (mgr == null || activity.checkSelfPermission(neededPermission()) != PackageManager.PERMISSION_GRANTED) {
            reportGroup(null)
            return
        }
        val ch = channel(mgr)
        try {
            mgr.requestGroupInfo(ch) { group -> reportGroup(group) }
        } catch (e: SecurityException) {
            Log.w(TAG, "requestGroupInfo failed", e)
            reportGroup(null)
        }
    }

    /** Joins another phone's group as a member, with the name and password from its code. The
     *  phone stays on its own Wi-Fi: Wi-Fi Direct runs beside it. Android 10 and later; the
     *  answer that counts comes later, as a "changed" event and then [queryLink]. */
    fun join(name: String, passphrase: String) {
        val mgr = manager
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.Q || mgr == null ||
            !activity.packageManager.hasSystemFeature(PackageManager.FEATURE_WIFI_DIRECT)
        ) {
            report("join_unsupported")
            return
        }
        if (!hasPermission()) {
            askThen("join_denied") { join(name, passphrase) }
            return
        }
        val wifi = activity.applicationContext.getSystemService(Context.WIFI_SERVICE) as WifiManager
        if (!wifi.isWifiEnabled) {
            report("join_wifi_off")
            return
        }
        val ch = channel(mgr)
        val turn = ++joinTurn
        listen()
        // A group of this phone's own (Fast Mode on here, or left from earlier) makes connect fail
        // as busy: remove it first.
        mgr.removeGroup(ch, object : WifiP2pManager.ActionListener {
            override fun onSuccess() = joinNow(mgr, ch, name, passphrase, turn)
            override fun onFailure(reason: Int) = joinNow(mgr, ch, name, passphrase, turn)
        })
    }

    @SuppressLint("MissingPermission") // join() checked it.
    private fun joinNow(mgr: WifiP2pManager, ch: WifiP2pManager.Channel, name: String, passphrase: String, turn: Int) {
        if (turn != joinTurn) return // Left meanwhile.
        val answer = object : WifiP2pManager.ActionListener {
            override fun onSuccess() = report("join_sent")
            override fun onFailure(reason: Int) = report("join_failed", reason)
        }
        try {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                // No device address: Android looks for the group with this name.
                val config = WifiP2pConfig.Builder()
                    .setNetworkName(name)
                    .setPassphrase(passphrase)
                    .build()
                mgr.connect(ch, config, answer)
            }
        } catch (e: RuntimeException) {
            // SecurityException (permission withdrawn), or IllegalArgumentException and
            // IllegalStateException (a name or password Android does not accept).
            Log.w(TAG, "connect failed", e)
            report("join_failed", -1)
        }
    }

    /** Reports the group this phone is in now, if any: whether it opened it, its name, and the
     *  address of the phone that did. */
    @SuppressLint("MissingPermission") // Checked just below.
    fun queryLink() {
        val mgr = manager
        if (mgr == null || !hasPermission()) {
            reportLink(null, null)
            return
        }
        val ch = channel(mgr)
        try {
            mgr.requestConnectionInfo(ch) { info ->
                if (info == null || !info.groupFormed) {
                    reportLink(null, null)
                } else {
                    try {
                        mgr.requestGroupInfo(ch) { group -> reportLink(info, group) }
                    } catch (e: SecurityException) {
                        reportLink(info, null)
                    }
                }
            }
        } catch (e: SecurityException) {
            Log.w(TAG, "requestConnectionInfo failed", e)
            reportLink(null, null)
        }
    }

    /** Leaves the group joined with [join], or stops joining it. */
    fun leave() {
        unlisten()
        joinTurn++
        // The permission prompt of a join may still be open: its answer starts nothing now.
        if (deniedEvent == "join_denied") waiting = null
        val mgr = manager
        if (mgr == null) {
            report("left")
            return
        }
        // A join under way is no group yet, so removing the group alone would let it finish.
        val ch = channel(mgr)
        mgr.cancelConnect(ch, object : WifiP2pManager.ActionListener {
            override fun onSuccess() = leaveGroup(mgr, ch)
            override fun onFailure(reason: Int) = leaveGroup(mgr, ch)
        })
    }

    private fun leaveGroup(mgr: WifiP2pManager, ch: WifiP2pManager.Channel) {
        mgr.removeGroup(ch, object : WifiP2pManager.ActionListener {
            override fun onSuccess() = report("left")
            override fun onFailure(reason: Int) = report("left")
        })
    }

    private fun reportLink(info: WifiP2pInfo?, group: WifiP2pGroup?) {
        val event = JSONObject().put("event", "link")
        if (info != null && info.groupFormed) {
            event.put("formed", true)
            event.put("owner", info.isGroupOwner)
            event.put("ssid", group?.networkName ?: "")
            info.groupOwnerAddress?.hostAddress?.let { event.put("host", it) }
        } else {
            event.put("formed", false)
        }
        send(event)
    }

    /** Ends the group, so the phone's Wi-Fi goes back to normal. */
    fun remove() {
        unlisten()
        val mgr = manager
        if (mgr == null) {
            report("removed")
            return
        }
        mgr.removeGroup(channel(mgr), object : WifiP2pManager.ActionListener {
            override fun onSuccess() = report("removed")
            override fun onFailure(reason: Int) = report("removed")
        })
    }

    /** The activity is going away: the group must not outlive it. */
    fun shutdown() {
        unlisten()
        val mgr = manager
        val ch = channel
        if (mgr != null && ch != null) {
            mgr.removeGroup(ch, null)
        }
        channel = null
    }

    private fun reportGroup(group: WifiP2pGroup?) {
        val event = JSONObject().put("event", "group")
        if (group != null && group.isGroupOwner) {
            event.put("ssid", group.networkName ?: "")
            event.put("pass", group.passphrase ?: "")
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) event.put("mhz", group.frequency)
            event.put("clients", group.clientList.size)
        }
        send(event)
    }

    private fun report(event: String, reason: Int? = null) {
        val json = JSONObject().put("event", event)
        if (reason != null) json.put("reason", reason)
        send(json)
    }

    private fun send(json: JSONObject) {
        try {
            nativeOnFastModeEvent(json.toString())
        } catch (e: UnsatisfiedLinkError) {
            Log.w(TAG, "Fast Mode event not delivered", e)
        }
    }

    private fun listen() {
        if (listening) return
        // The app's context, not the screen's: Fast Mode may outlive the screen.
        val context = activity.applicationContext
        val filter = IntentFilter().apply {
            addAction(WifiP2pManager.WIFI_P2P_STATE_CHANGED_ACTION)
            addAction(WifiP2pManager.WIFI_P2P_CONNECTION_CHANGED_ACTION)
        }
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            context.registerReceiver(changes, filter, Context.RECEIVER_NOT_EXPORTED)
        } else {
            context.registerReceiver(changes, filter)
        }
        listening = true
    }

    private fun unlisten() {
        if (!listening) return
        try {
            activity.applicationContext.unregisterReceiver(changes)
        } catch (_: IllegalArgumentException) {
        }
        listening = false
    }

    companion object {
        private const val TAG = "GlideSend"

        /** Android 13+ asks for "Nearby devices" (declared neverForLocation); older versions
         *  tie Wi-Fi Direct to the location permission. */
        private fun neededPermission(): String =
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) Manifest.permission.NEARBY_WIFI_DEVICES
            else Manifest.permission.ACCESS_FINE_LOCATION

        /** Android 12 ignores a request for the fine location without the coarse one. */
        private fun permissionsToAsk(): Array<String> =
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) arrayOf(Manifest.permission.NEARBY_WIFI_DEVICES)
            else arrayOf(Manifest.permission.ACCESS_FINE_LOCATION, Manifest.permission.ACCESS_COARSE_LOCATION)

        @JvmStatic
        external fun nativeOnFastModeEvent(json: String)
    }
}
