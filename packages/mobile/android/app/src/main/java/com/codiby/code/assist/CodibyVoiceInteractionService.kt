package com.codiby.code.assist

import android.service.voice.VoiceInteractionService

/**
 * Makes Codiby eligible as the phone's digital assistant (Settings → Apps →
 * Default apps → Digital assistant app). The system binds it while Codiby
 * holds the role; the work happens in [CodibyVoiceSessionService].
 */
class CodibyVoiceInteractionService : VoiceInteractionService()
