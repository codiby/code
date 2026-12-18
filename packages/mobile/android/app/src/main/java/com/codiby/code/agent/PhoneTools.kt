package com.codiby.code.agent

import android.Manifest
import android.annotation.SuppressLint
import android.app.AlarmManager
import android.app.NotificationManager
import android.content.ContentUris
import android.content.ContentValues
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.hardware.camera2.CameraCharacteristics
import android.hardware.camera2.CameraManager
import android.location.Geocoder
import android.location.Location
import android.location.LocationManager
import android.media.AudioManager
import android.media.session.MediaController
import android.media.session.MediaSessionManager
import android.media.session.PlaybackState
import android.net.ConnectivityManager
import android.net.NetworkCapabilities
import android.net.Uri
import android.os.BatteryManager
import android.os.Build
import android.os.PowerManager
import android.provider.AlarmClock
import android.provider.CalendarContract
import android.provider.ContactsContract
import android.telephony.SmsManager
import android.view.KeyEvent
import com.codiby.code.assist.AssistContext
import org.json.JSONObject
import java.text.DateFormat
import java.time.OffsetDateTime
import java.time.ZoneId
import java.time.ZonedDateTime
import java.util.Calendar
import java.util.Date
import java.util.TimeZone
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

/**
 * The phone's own abilities for agents (core mcp/phone-tools.ts): clock,
 * agenda, people, places and controls. Each command returns a summary for
 * the phone's log and a result whose `text` (a read) or `done` (an action)
 * the agent gets.
 *
 * What touches other people (calls, texts) is approved on the phone with
 * [approve], whatever the bridge decided. A missing Android permission is
 * reported with where to grant it, never asked for from here: the request
 * dialog needs an activity, and the agent may be talking to a locked phone.
 */
class PhoneTools(
    private val context: Context,
    private val approve: (action: String, reason: String) -> Unit,
) {
    /** The commands this class handles. */
    fun handles(command: String) = command in COMMANDS

    fun run(command: String, args: JSONObject): Pair<String, JSONObject> = when (command) {
        "screen_context" -> screenContext(args)
        "timer_set" -> timerSet(args)
        "alarm_set" -> alarmSet(args)
        "alarm_next" -> alarmNext()
        "alarm_dismiss" -> alarmDismiss(args)
        "calendar_events" -> calendarEvents(args)
        "calendar_add" -> calendarAdd(args)
        "contacts_search" -> contactsSearch(args)
        "call" -> call(args)
        "sms_send" -> smsSend(args)
        "location" -> location()
        "navigate" -> navigate(args)
        "media" -> media(args)
        "volume" -> volume(args)
        "flashlight" -> flashlight(args)
        "dnd" -> dnd(args)
        "device_state" -> deviceState()
        else -> throw IllegalArgumentException("Unknown command: $command")
    }

    // ---------------------------------------------------------------- helpers

    private fun done(summary: String, text: String = summary) = summary to JSONObject().put("done", text)
    private fun read(summary: String, text: String) = summary to JSONObject().put("text", text)

    private fun need(permission: String, what: String) {
        if (context.checkSelfPermission(permission) != PackageManager.PERMISSION_GRANTED) {
            throw IllegalStateException(
                "Codiby has no permission for $what on the phone. The user can grant it in Codiby → Settings → Phone tools → Grant permissions.",
            )
        }
    }

    /** Starts another app's screen from the service (the panel or the accessibility service makes this allowed). */
    private fun launch(intent: Intent, what: String) {
        intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        if (intent.resolveActivity(context.packageManager) == null) {
            throw IllegalStateException("No app on the phone can $what.")
        }
        context.startActivity(intent)
    }

    private fun parseTime(value: String?): Long? {
        if (value.isNullOrBlank()) return null
        return try {
            OffsetDateTime.parse(value).toInstant().toEpochMilli()
        } catch (_: Exception) {
            try {
                java.time.LocalDateTime.parse(value).atZone(ZoneId.systemDefault()).toInstant().toEpochMilli()
            } catch (_: Exception) {
                throw IllegalArgumentException("Could not read the time \"$value\": use ISO-8601, e.g. 2026-12-19T09:00:00-07:00.")
            }
        }
    }

    private fun format(millis: Long, allDay: Boolean = false): String {
        val zone = if (allDay) TimeZone.getTimeZone("UTC") else TimeZone.getDefault()
        val date = DateFormat.getDateInstance(DateFormat.MEDIUM).apply { timeZone = zone }.format(Date(millis))
        if (allDay) return "$date (all day)"
        val time = DateFormat.getTimeInstance(DateFormat.SHORT).apply { timeZone = zone }.format(Date(millis))
        return "$date $time"
    }

    // ---------------------------------------------------------- assistant

    private fun screenContext(args: JSONObject): Pair<String, JSONObject> {
        val captured = AssistContext.latest
            ?: throw IllegalStateException(
                "No screen was captured. The phone hands it to Codiby only when the assistant is opened with the side key, and only with \"Use text from screen\" on (Settings → Apps → Default apps → Digital assistant app).",
            )
        val result = JSONObject()
            .put("app", captured.appLabel)
            .put("package", captured.packageName)
            .put("text", captured.text)
            .put("capturedAt", captured.at)
        if (args.optBoolean("screenshot") && captured.screenshot != null) {
            result.put("screenshot", JSONObject().put("mime", "image/jpeg").put("data", captured.screenshot))
        }
        return "Read the screen under the assistant (${captured.appLabel})" to result
    }

    // ------------------------------------------------------------- clock

    private fun timerSet(args: JSONObject): Pair<String, JSONObject> {
        val seconds = args.optInt("seconds", 0)
        if (seconds !in 1..86_400) throw IllegalArgumentException("seconds must be between 1 and 86400")
        val label = args.optString("label").trim()
        launch(Intent(AlarmClock.ACTION_SET_TIMER).apply {
            putExtra(AlarmClock.EXTRA_LENGTH, seconds)
            putExtra(AlarmClock.EXTRA_SKIP_UI, true)
            if (label.isNotEmpty()) putExtra(AlarmClock.EXTRA_MESSAGE, label)
        }, "set timers")
        val length = listOfNotNull(
            (seconds / 3600).takeIf { it > 0 }?.let { "$it h" },
            (seconds % 3600 / 60).takeIf { it > 0 }?.let { "$it min" },
            (seconds % 60).takeIf { it > 0 }?.let { "$it s" },
        ).joinToString(" ")
        return done("Timer $length${if (label.isNotEmpty()) " ($label)" else ""}", "Started a $length timer${if (label.isNotEmpty()) " \"$label\"" else ""}.")
    }

    private val dayCodes = mapOf(
        "sun" to Calendar.SUNDAY, "mon" to Calendar.MONDAY, "tue" to Calendar.TUESDAY, "wed" to Calendar.WEDNESDAY,
        "thu" to Calendar.THURSDAY, "fri" to Calendar.FRIDAY, "sat" to Calendar.SATURDAY,
    )

    private fun alarmSet(args: JSONObject): Pair<String, JSONObject> {
        val hour = args.optInt("hour", -1)
        val minutes = args.optInt("minutes", -1)
        if (hour !in 0..23 || minutes !in 0..59) throw IllegalArgumentException("hour must be 0-23 and minutes 0-59")
        val days = args.optJSONArray("days")?.let { arr ->
            (0 until arr.length()).mapNotNull { dayCodes[arr.optString(it).lowercase().take(3)] }
        } ?: emptyList()
        val label = args.optString("label").trim()
        launch(Intent(AlarmClock.ACTION_SET_ALARM).apply {
            putExtra(AlarmClock.EXTRA_HOUR, hour)
            putExtra(AlarmClock.EXTRA_MINUTES, minutes)
            putExtra(AlarmClock.EXTRA_SKIP_UI, true)
            putExtra(AlarmClock.EXTRA_VIBRATE, args.optBoolean("vibrate", true))
            if (days.isNotEmpty()) putExtra(AlarmClock.EXTRA_DAYS, ArrayList(days))
            if (label.isNotEmpty()) putExtra(AlarmClock.EXTRA_MESSAGE, label)
        }, "set alarms")
        val at = "%02d:%02d".format(hour, minutes)
        val repeat = if (days.isEmpty()) "" else " every ${args.optJSONArray("days")?.let { a -> (0 until a.length()).joinToString(", ") { a.optString(it) } }}"
        return done("Alarm $at$repeat", "Set an alarm for $at$repeat${if (label.isNotEmpty()) " \"$label\"" else ""}.")
    }

    private fun alarmNext(): Pair<String, JSONObject> {
        val alarms = context.getSystemService(Context.ALARM_SERVICE) as AlarmManager
        val next = alarms.nextAlarmClock ?: return read("Next alarm: none", "No alarm is set to go off.")
        return read("Next alarm", "The next alarm goes off ${format(next.triggerTime)}.")
    }

    private fun alarmDismiss(args: JSONObject): Pair<String, JSONObject> {
        if (args.optBoolean("snooze")) {
            launch(Intent(AlarmClock.ACTION_SNOOZE_ALARM), "snooze alarms")
            return done("Snoozed the alarm", "Snoozed the ringing alarm.")
        }
        val intent = Intent(AlarmClock.ACTION_DISMISS_ALARM)
        val label = args.optString("label").trim()
        val description = when {
            args.has("hour") -> {
                intent.putExtra(AlarmClock.EXTRA_ALARM_SEARCH_MODE, AlarmClock.ALARM_SEARCH_MODE_TIME)
                intent.putExtra(AlarmClock.EXTRA_HOUR, args.optInt("hour"))
                intent.putExtra(AlarmClock.EXTRA_MINUTES, args.optInt("minutes", 0))
                "the %02d:%02d alarm".format(args.optInt("hour"), args.optInt("minutes", 0))
            }
            label.isNotEmpty() -> {
                intent.putExtra(AlarmClock.EXTRA_ALARM_SEARCH_MODE, AlarmClock.ALARM_SEARCH_MODE_LABEL)
                intent.putExtra(AlarmClock.EXTRA_MESSAGE, label)
                "the \"$label\" alarm"
            }
            else -> {
                intent.putExtra(AlarmClock.EXTRA_ALARM_SEARCH_MODE, AlarmClock.ALARM_SEARCH_MODE_NEXT)
                "the next alarm"
            }
        }
        launch(intent, "turn off alarms")
        return done("Turned off $description", "Asked the clock app to turn off $description.")
    }

    // ------------------------------------------------------------ agenda

    private fun calendarEvents(args: JSONObject): Pair<String, JSONObject> {
        need(Manifest.permission.READ_CALENDAR, "the calendar")
        val from = parseTime(args.optString("from")) ?: System.currentTimeMillis()
        val to = parseTime(args.optString("to"))
            ?: ZonedDateTime.now().plusDays(2).toLocalDate().atStartOfDay(ZoneId.systemDefault()).toInstant().toEpochMilli()
        val query = args.optString("query").trim().lowercase()
        val uri = CalendarContract.Instances.CONTENT_URI.buildUpon().also {
            ContentUris.appendId(it, from)
            ContentUris.appendId(it, to)
        }.build()
        val lines = mutableListOf<String>()
        context.contentResolver.query(
            uri,
            arrayOf(
                CalendarContract.Instances.TITLE, CalendarContract.Instances.BEGIN, CalendarContract.Instances.END,
                CalendarContract.Instances.ALL_DAY, CalendarContract.Instances.EVENT_LOCATION,
                CalendarContract.Instances.CALENDAR_DISPLAY_NAME,
            ),
            null, null, "${CalendarContract.Instances.BEGIN} ASC",
        )?.use { c ->
            while (c.moveToNext() && lines.size < 100) {
                val title = c.getString(0).orEmpty()
                val place = c.getString(4).orEmpty()
                if (query.isNotEmpty() && !title.lowercase().contains(query) && !place.lowercase().contains(query)) continue
                val allDay = c.getInt(3) == 1
                val time = if (allDay) format(c.getLong(1), true) else "${format(c.getLong(1))} – ${DateFormat.getTimeInstance(DateFormat.SHORT).format(Date(c.getLong(2)))}"
                lines += "• $time · ${title.ifBlank { "(no title)" }}${if (place.isNotBlank()) " · $place" else ""} · ${c.getString(5).orEmpty()}"
            }
        }
        val range = "${format(from)} to ${format(to)}"
        return read(
            "Read ${lines.size} events",
            if (lines.isEmpty()) "No events from $range." else "Events from $range:\n${lines.joinToString("\n")}",
        )
    }

    private fun calendarAdd(args: JSONObject): Pair<String, JSONObject> {
        need(Manifest.permission.WRITE_CALENDAR, "the calendar")
        need(Manifest.permission.READ_CALENDAR, "the calendar")
        val title = args.optString("title").trim().ifEmpty { throw IllegalArgumentException("title is required") }
        val allDay = args.optBoolean("allDay")
        var start = parseTime(args.optString("start")) ?: throw IllegalArgumentException("start is required")
        var end = parseTime(args.optString("end"))
        if (allDay) {
            // All-day events are stored at UTC midnight.
            val day = java.time.Instant.ofEpochMilli(start).atZone(ZoneId.systemDefault()).toLocalDate()
            start = day.atStartOfDay(ZoneId.of("UTC")).toInstant().toEpochMilli()
            end = day.plusDays(1).atStartOfDay(ZoneId.of("UTC")).toInstant().toEpochMilli()
        }
        val calendarId = primaryCalendar() ?: throw IllegalStateException("The phone has no calendar that can be written to.")
        val values = ContentValues().apply {
            put(CalendarContract.Events.CALENDAR_ID, calendarId)
            put(CalendarContract.Events.TITLE, title)
            put(CalendarContract.Events.DTSTART, start)
            put(CalendarContract.Events.DTEND, end ?: (start + 3_600_000))
            put(CalendarContract.Events.ALL_DAY, if (allDay) 1 else 0)
            put(CalendarContract.Events.EVENT_TIMEZONE, if (allDay) "UTC" else TimeZone.getDefault().id)
            args.optString("location").takeIf { it.isNotBlank() }?.let { put(CalendarContract.Events.EVENT_LOCATION, it) }
            args.optString("notes").takeIf { it.isNotBlank() }?.let { put(CalendarContract.Events.DESCRIPTION, it) }
        }
        val eventUri = context.contentResolver.insert(CalendarContract.Events.CONTENT_URI, values)
            ?: throw IllegalStateException("The calendar did not take the event.")
        val alert = args.optInt("alertMinutes", 10)
        if (alert >= 0) {
            context.contentResolver.insert(CalendarContract.Reminders.CONTENT_URI, ContentValues().apply {
                put(CalendarContract.Reminders.EVENT_ID, ContentUris.parseId(eventUri))
                put(CalendarContract.Reminders.MINUTES, alert)
                put(CalendarContract.Reminders.METHOD, CalendarContract.Reminders.METHOD_ALERT)
            })
        }
        return done("Event \"$title\"", "Added \"$title\" on ${format(start, allDay)}${if (alert >= 0) ", with an alert $alert min before" else ""}.")
    }

    private fun primaryCalendar(): Long? {
        val writable = "${CalendarContract.Calendars.CALENDAR_ACCESS_LEVEL} >= ${CalendarContract.Calendars.CAL_ACCESS_CONTRIBUTOR} AND ${CalendarContract.Calendars.VISIBLE} = 1"
        context.contentResolver.query(
            CalendarContract.Calendars.CONTENT_URI,
            arrayOf(CalendarContract.Calendars._ID, CalendarContract.Calendars.IS_PRIMARY, CalendarContract.Calendars.ACCOUNT_TYPE),
            writable, null, null,
        )?.use { c ->
            var first: Long? = null
            var google: Long? = null
            while (c.moveToNext()) {
                val id = c.getLong(0)
                if (c.getInt(1) == 1) return id
                if (first == null) first = id
                if (google == null && c.getString(2) == "com.google") google = id
            }
            return google ?: first
        }
        return null
    }

    // ------------------------------------------------------------ people

    private fun contactsSearch(args: JSONObject): Pair<String, JSONObject> {
        need(Manifest.permission.READ_CONTACTS, "contacts")
        val query = args.optString("query").trim().ifEmpty { throw IllegalArgumentException("query is required") }
        val people = linkedMapOf<String, MutableList<String>>()
        context.contentResolver.query(
            Uri.withAppendedPath(ContactsContract.CommonDataKinds.Phone.CONTENT_FILTER_URI, Uri.encode(query)),
            arrayOf(
                ContactsContract.CommonDataKinds.Phone.DISPLAY_NAME,
                ContactsContract.CommonDataKinds.Phone.NUMBER,
                ContactsContract.CommonDataKinds.Phone.TYPE,
                ContactsContract.CommonDataKinds.Phone.LABEL,
            ),
            null, null, null,
        )?.use { c ->
            while (c.moveToNext() && people.size < 15) {
                val name = c.getString(0).orEmpty()
                val type = ContactsContract.CommonDataKinds.Phone.getTypeLabel(context.resources, c.getInt(2), c.getString(3)).toString()
                val number = "${c.getString(1)} ($type)"
                val list = people.getOrPut(name) { mutableListOf() }
                if (number !in list) list += number
            }
        }
        if (people.isEmpty()) return read("No contact matches \"$query\"", "No contact matches \"$query\".")
        return read("Found ${people.size} contacts", people.entries.joinToString("\n") { (name, numbers) -> "• $name: ${numbers.joinToString(", ")}" })
    }

    private fun call(args: JSONObject): Pair<String, JSONObject> {
        need(Manifest.permission.CALL_PHONE, "phone calls")
        val number = args.optString("number").trim().ifEmpty { throw IllegalArgumentException("number is required") }
        val who = args.optString("name").trim().ifEmpty { number }
        approve("Call $who${if (who != number) " ($number)" else ""}", args.optString("reason"))
        launch(Intent(Intent.ACTION_CALL, Uri.fromParts("tel", number, null)), "make calls")
        return done("Called $who", "Calling $who.")
    }

    private fun smsSend(args: JSONObject): Pair<String, JSONObject> {
        need(Manifest.permission.SEND_SMS, "text messages")
        val number = args.optString("number").trim().ifEmpty { throw IllegalArgumentException("number is required") }
        val text = args.optString("text").trim().ifEmpty { throw IllegalArgumentException("text is required") }
        val who = args.optString("name").trim().ifEmpty { number }
        approve("Text $who${if (who != number) " ($number)" else ""}: “${text.take(300)}”", args.optString("reason"))
        @Suppress("DEPRECATION")
        val sms = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) context.getSystemService(SmsManager::class.java) else SmsManager.getDefault()
        sms.sendMultipartTextMessage(number, null, sms.divideMessage(text), null, null)
        return done("Texted $who", "Sent the text to $who.")
    }

    // ------------------------------------------------------------ places

    @SuppressLint("MissingPermission")
    private fun location(): Pair<String, JSONObject> {
        val fine = context.checkSelfPermission(Manifest.permission.ACCESS_FINE_LOCATION) == PackageManager.PERMISSION_GRANTED
        if (!fine) need(Manifest.permission.ACCESS_COARSE_LOCATION, "location")
        val manager = context.getSystemService(Context.LOCATION_SERVICE) as LocationManager
        val providers = listOf(LocationManager.GPS_PROVIDER, LocationManager.NETWORK_PROVIDER, LocationManager.PASSIVE_PROVIDER)
            .filter { runCatching { manager.isProviderEnabled(it) }.getOrDefault(false) }
        if (providers.isEmpty()) throw IllegalStateException("Location is turned off on the phone.")
        var fix: Location? = null
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            val provider = if (LocationManager.FUSED_PROVIDER in providers || manager.allProviders.contains(LocationManager.FUSED_PROVIDER)) {
                LocationManager.FUSED_PROVIDER
            } else providers.first()
            val latch = CountDownLatch(1)
            manager.getCurrentLocation(provider, null, context.mainExecutor) { fix = it; latch.countDown() }
            latch.await(10, TimeUnit.SECONDS)
        }
        if (fix == null) {
            fix = providers.mapNotNull { runCatching { manager.getLastKnownLocation(it) }.getOrNull() }.maxByOrNull { it.time }
        }
        val at = fix ?: throw IllegalStateException("The phone could not get a location fix. Try again outside or with Wi-Fi on.")
        val address = runCatching {
            @Suppress("DEPRECATION")
            Geocoder(context).getFromLocation(at.latitude, at.longitude, 1)?.firstOrNull()?.getAddressLine(0)
        }.getOrNull()
        val age = (System.currentTimeMillis() - at.time) / 1000
        val text = buildString {
            append("%.6f, %.6f (±%d m".format(at.latitude, at.longitude, at.accuracy.toInt()))
            append(if (age > 120) ", ${age / 60} min old)" else ")")
            if (!address.isNullOrBlank()) append("\n$address")
        }
        return read("Read the location", text)
    }

    private fun navigate(args: JSONObject): Pair<String, JSONObject> {
        val destination = args.optString("destination").trim().ifEmpty { throw IllegalArgumentException("destination is required") }
        val mode = when (args.optString("mode")) { "walking" -> "w"; "bicycling" -> "b"; "transit" -> "r"; else -> "d" }
        val google = Intent(Intent.ACTION_VIEW, Uri.parse("google.navigation:q=${Uri.encode(destination)}&mode=$mode"))
        val generic = Intent(Intent.ACTION_VIEW, Uri.parse("geo:0,0?q=${Uri.encode(destination)}"))
        launch(if (google.resolveActivity(context.packageManager) != null) google else generic, "show maps")
        return done("Directions to $destination", "Opened directions to $destination.")
    }

    // ---------------------------------------------------------- controls

    private fun media(args: JSONObject): Pair<String, JSONObject> {
        val audio = context.getSystemService(Context.AUDIO_SERVICE) as AudioManager
        val action = args.optString("action")
        if (action == "status") {
            val controller = activeMedia()
            val meta = controller?.metadata
            val title = meta?.getString(android.media.MediaMetadata.METADATA_KEY_TITLE)
            val artist = meta?.getString(android.media.MediaMetadata.METADATA_KEY_ARTIST)
            val playing = controller?.playbackState?.state == PlaybackState.STATE_PLAYING || audio.isMusicActive
            val text = when {
                title != null -> "${if (playing) "Playing" else "Paused"}: $title${artist?.let { " — $it" } ?: ""} (${appLabel(controller.packageName)})"
                playing -> "Something is playing (the phone does not say what)."
                else -> "Nothing is playing."
            }
            return read("Media status", text)
        }
        val code = when (action) {
            "play" -> KeyEvent.KEYCODE_MEDIA_PLAY
            "pause" -> KeyEvent.KEYCODE_MEDIA_PAUSE
            "toggle" -> KeyEvent.KEYCODE_MEDIA_PLAY_PAUSE
            "next" -> KeyEvent.KEYCODE_MEDIA_NEXT
            "previous" -> KeyEvent.KEYCODE_MEDIA_PREVIOUS
            else -> throw IllegalArgumentException("Unknown media action: $action")
        }
        audio.dispatchMediaKeyEvent(KeyEvent(KeyEvent.ACTION_DOWN, code))
        audio.dispatchMediaKeyEvent(KeyEvent(KeyEvent.ACTION_UP, code))
        return done("Media: $action", "Sent $action to the player.")
    }

    /** The playing session, when the notification listener is on (needed to see other apps' sessions). */
    private fun activeMedia(): MediaController? = runCatching {
        val manager = context.getSystemService(Context.MEDIA_SESSION_SERVICE) as MediaSessionManager
        val listener = android.content.ComponentName(context, PhoneNotificationListener::class.java)
        val sessions = manager.getActiveSessions(listener)
        sessions.firstOrNull { it.playbackState?.state == PlaybackState.STATE_PLAYING } ?: sessions.firstOrNull()
    }.getOrNull()

    private fun appLabel(pkg: String): String = runCatching {
        context.packageManager.getApplicationLabel(context.packageManager.getApplicationInfo(pkg, 0)).toString()
    }.getOrDefault(pkg)

    private fun volume(args: JSONObject): Pair<String, JSONObject> {
        val audio = context.getSystemService(Context.AUDIO_SERVICE) as AudioManager
        val ringer = args.optString("ringer")
        if (ringer.isNotEmpty()) {
            val mode = when (ringer) {
                "normal" -> AudioManager.RINGER_MODE_NORMAL
                "vibrate" -> AudioManager.RINGER_MODE_VIBRATE
                "silent" -> AudioManager.RINGER_MODE_SILENT
                else -> throw IllegalArgumentException("ringer must be normal, vibrate or silent")
            }
            try {
                audio.ringerMode = mode
            } catch (_: SecurityException) {
                throw IllegalStateException("Silent mode needs Do Not Disturb access: Codiby → Settings → Phone tools → Allow Do Not Disturb.")
            }
            return done("Ringer $ringer", "Ringer set to $ringer.")
        }
        val (stream, name) = when (args.optString("stream", "media")) {
            "ring" -> AudioManager.STREAM_RING to "ringtone"
            "alarm" -> AudioManager.STREAM_ALARM to "alarm"
            "notification" -> AudioManager.STREAM_NOTIFICATION to "notification"
            else -> AudioManager.STREAM_MUSIC to "media"
        }
        val max = audio.getStreamMaxVolume(stream)
        if (!args.has("percent")) {
            val now = audio.getStreamVolume(stream) * 100 / max
            return read("Volume $name $now%", "The $name volume is at $now%.")
        }
        val percent = args.optInt("percent").coerceIn(0, 100)
        try {
            audio.setStreamVolume(stream, Math.round(percent * max / 100f), 0)
        } catch (_: SecurityException) {
            throw IllegalStateException("Do Not Disturb is on and blocks this change. Turn it off first, or allow Codiby to control it in Settings → Phone tools.")
        }
        return done("Volume $name $percent%", "Set the $name volume to $percent%.")
    }

    private fun flashlight(args: JSONObject): Pair<String, JSONObject> {
        val cameras = context.getSystemService(Context.CAMERA_SERVICE) as CameraManager
        val id = cameras.cameraIdList.firstOrNull {
            cameras.getCameraCharacteristics(it).get(CameraCharacteristics.FLASH_INFO_AVAILABLE) == true
        } ?: throw IllegalStateException("The phone has no flashlight.")
        val on = args.optBoolean("on")
        cameras.setTorchMode(id, on)
        return done("Flashlight ${if (on) "on" else "off"}", "Turned the flashlight ${if (on) "on" else "off"}.")
    }

    private fun dnd(args: JSONObject): Pair<String, JSONObject> {
        val notifications = context.getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
        if (!notifications.isNotificationPolicyAccessGranted) {
            throw IllegalStateException("Codiby cannot change Do Not Disturb yet. The user can allow it in Codiby → Settings → Phone tools → Allow Do Not Disturb.")
        }
        val (filter, name) = when (args.optString("mode")) {
            "off" -> NotificationManager.INTERRUPTION_FILTER_ALL to "off"
            "priority" -> NotificationManager.INTERRUPTION_FILTER_PRIORITY to "priority only"
            "alarms" -> NotificationManager.INTERRUPTION_FILTER_ALARMS to "alarms only"
            "silence" -> NotificationManager.INTERRUPTION_FILTER_NONE to "total silence"
            else -> throw IllegalArgumentException("mode must be off, priority, alarms or silence")
        }
        notifications.setInterruptionFilter(filter)
        return done("Do Not Disturb: $name", if (name == "off") "Turned Do Not Disturb off." else "Turned Do Not Disturb on ($name).")
    }

    private fun deviceState(): Pair<String, JSONObject> {
        val battery = context.getSystemService(Context.BATTERY_SERVICE) as BatteryManager
        val level = battery.getIntProperty(BatteryManager.BATTERY_PROPERTY_CAPACITY)
        val charging = battery.isCharging
        val connectivity = context.getSystemService(Context.CONNECTIVITY_SERVICE) as ConnectivityManager
        val caps = connectivity.getNetworkCapabilities(connectivity.activeNetwork)
        val network = when {
            caps == null -> "offline"
            caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) -> "Wi-Fi"
            caps.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR) -> "mobile data"
            caps.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET) -> "ethernet"
            else -> "connected"
        }
        val power = context.getSystemService(Context.POWER_SERVICE) as PowerManager
        val keyguard = context.getSystemService(Context.KEYGUARD_SERVICE) as android.app.KeyguardManager
        val audio = context.getSystemService(Context.AUDIO_SERVICE) as AudioManager
        val ringer = when (audio.ringerMode) { AudioManager.RINGER_MODE_SILENT -> "silent"; AudioManager.RINGER_MODE_VIBRATE -> "vibrate"; else -> "normal" }
        val notifications = context.getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
        val dnd = when (notifications.currentInterruptionFilter) {
            NotificationManager.INTERRUPTION_FILTER_ALL -> "off"
            NotificationManager.INTERRUPTION_FILTER_PRIORITY -> "priority only"
            NotificationManager.INTERRUPTION_FILTER_ALARMS -> "alarms only"
            NotificationManager.INTERRUPTION_FILTER_NONE -> "total silence"
            else -> "unknown"
        }
        val zone = TimeZone.getDefault()
        val text = listOf(
            "Battery: $level%${if (charging) ", charging" else ""}",
            "Network: $network",
            "Screen: ${if (power.isInteractive) "on" else "off"}${if (keyguard.isKeyguardLocked) ", locked" else ", unlocked"}",
            "Ringer: $ringer · Do Not Disturb: $dnd",
            "Local time: ${format(System.currentTimeMillis())} · timezone ${zone.id} (UTC${ZonedDateTime.now().offset})",
        ).joinToString("\n")
        return read("Read the device state", text)
    }

    companion object {
        val COMMANDS = setOf(
            "screen_context", "timer_set", "alarm_set", "alarm_next", "alarm_dismiss", "calendar_events", "calendar_add",
            "contacts_search", "call", "sms_send", "location", "navigate", "media", "volume", "flashlight", "dnd",
            "device_state",
        )
    }
}
