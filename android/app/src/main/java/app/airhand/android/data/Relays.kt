package app.airhand.android.data

import org.json.JSONArray
import org.json.JSONObject

/** 地址决定连接、证书和设备的归属，备注名只用于显示。 */
data class Relay(
    val server: String,
    val fingerprint: String = "",
    val name: String = "",
    val remembered: String? = null,
    val share: Boolean = false,
) {
    val label get() = name.ifBlank { server }

    fun trustJson(): Any = if (fingerprint.isBlank() && remembered != null) {
        JSONObject().put("server", server).put("fp", remembered)
    } else JSONObject.NULL

    fun toJson(): JSONObject = JSONObject().put("server", server).put("name", name)
        .put("fingerprint", fingerprint).put("remembered", remembered).put("share", share)

    /** 改备注或首次记住证书不需要重连。 */
    fun needsRestart(next: Relay?) = next == null || server != next.server || fingerprint != next.fingerprint ||
        (remembered != null && remembered != next.remembered)

    companion object {
        const val MAX_EXTRA = 16
        const val MAX_NAME = 60

        fun canonicalAddress(value: String): String? {
            val s = value.trim()
            if (s.length > 512) return null
            val host = s.substringBeforeLast(':', "")
            val port = s.substringAfterLast(':')
            if (host.isEmpty() || port.any { it !in '0'..'9' }) return null
            val number = port.toIntOrNull()?.takeIf { it in 1..65535 } ?: return null
            if (host.startsWith('[') && host.endsWith(']')) {
                val ip = ipv6(host.substring(1, host.length - 1)) ?: return null
                return "[$ip]:$number"
            }
            val domain = host.removeSuffix(".")
            if (domain.all { it in '0'..'9' || it == '.' }) {
                return ipv4(host)?.let { "$host:$number" }
            }
            if (domain.length > 253 || domain.split('.').any { label ->
                    label.length !in 1..63 || label.startsWith('-') || label.endsWith('-') ||
                        label.any { it !in 'a'..'z' && it !in 'A'..'Z' && it !in '0'..'9' && it != '-' }
                }) return null
            return "${domain.lowercase()}:$number"
        }

        fun validAddress(value: String): Boolean = canonicalAddress(value) != null

        private fun ipv4(s: String): List<Int>? = s.split('.').takeIf { it.size == 4 }?.map {
            if (it.length !in 1..3 || it.length > 1 && it.startsWith('0') || it.any { c -> c !in '0'..'9' }) return null
            it.toInt().takeIf { n -> n <= 255 } ?: return null
        }

        /** 展开成八组后只压缩最长的连续零（等长时取第一段）。 */
        private fun ipv6(literal: String): String? {
            var ip = literal.substringBefore('%')
            if (':' !in ip) return null
            val scope = if ('%' in literal) {
                val digits = literal.substringAfter('%')
                if (digits.any { it !in '0'..'9' }) return null
                digits.toUIntOrNull() ?: return null
            } else 0u
            if ('.' in ip) {
                val (a, b, c, d) = ipv4(ip.substringAfterLast(':')) ?: return null
                ip = "${ip.substringBeforeLast(':')}:${(a * 256 + b).toString(16)}:${(c * 256 + d).toString(16)}"
            }
            fun groups(part: String): List<Int>? {
                if (part.isEmpty()) return emptyList()
                return part.split(':').map {
                    if (it.length !in 1..4 || it.any { c -> c !in '0'..'9' && c !in 'a'..'f' && c !in 'A'..'F' }) return null
                    it.toInt(16)
                }
            }
            val left = groups(ip.substringBefore("::")) ?: return null
            val right = groups(ip.substringAfter("::", "")) ?: return null
            val missing = 8 - left.size - right.size
            if (missing < 0 || ("::" in ip) != (missing > 0)) return null
            val words = left + List(missing) { 0 } + right
            val suffix = if (scope == 0u) "" else "%$scope"
            if (words.take(5).all { it == 0 } && words[5] == 0xffff) {
                return "::ffff:${words[6] / 256}.${words[6] % 256}.${words[7] / 256}.${words[7] % 256}$suffix"
            }
            var start = 0
            var longest = 1
            var zeros = 0
            for ((i, word) in words.withIndex()) {
                zeros = if (word == 0) zeros + 1 else 0
                if (zeros > longest) {
                    start = i + 1 - zeros
                    longest = zeros
                }
            }
            val parts = words.map { it.toString(16) }
            return if (longest == 1) parts.joinToString(":") + suffix else
                parts.take(start).joinToString(":") + "::" + parts.drop(start + longest).joinToString(":") + suffix
        }

        fun normalizeFp(value: String): String? {
            val hex = value.filterNot { it == ':' || it.isWhitespace() }.lowercase()
            return hex.takeIf { it.isEmpty() || it.length == 64 && it.all { c -> c in '0'..'9' || c in 'a'..'f' } }
        }

        fun parseList(array: JSONArray?, primary: String): List<Relay> = buildList {
            if (array == null) return@buildList
            for (i in 0 until minOf(array.length(), MAX_EXTRA)) {
                val o = array.optJSONObject(i) ?: continue
                val server = o.optString("server").trim()
                if (!validAddress(server) || server.equals(primary, true) || any { it.server.equals(server, true) }) continue
                val fp = normalizeFp(o.opt("fingerprint") as? String ?: continue) ?: continue
                // 损坏的信任记录不能当成“尚未连接过”。
                val learned = if (!o.has("remembered")) null else normalizeFp(o.optString("remembered"))?.ifEmpty { null } ?: continue
                add(Relay(server, fp, o.optString("name").trim().take(MAX_NAME), learned, share = o.optBoolean("share", false)))
            }
        }
    }
}

val Settings.primaryRelay get() = Relay(server, fingerprint, remembered = learnedFp)
val Settings.servers get() = listOf(primaryRelay) + relays
val Settings.sharedExtraRelays get() = relays.filter { it.share }
val Settings.selectedRelay get() = relays.firstOrNull { it.server == selectedServer } ?: primaryRelay
fun Settings.relay(address: String) = if (address == server) primaryRelay else relays.firstOrNull { it.server == address }

val Settings.controllerServer: String get() = if (lanControl) Lan.SERVER else selectedRelay.server

fun Settings.selectRelay(address: String) = when {
    address == server -> copy(selectedServer = "", lanControl = false)
    relays.any { it.server == address } -> copy(selectedServer = address, lanControl = false)
    else -> this
}

fun Settings.setRelayShare(address: String, share: Boolean): Settings = copy(
    relays = relays.map { if (it.server == address) it.copy(share = share) else it },
)

/** 在最新的设置上合并修改，不能用打开对话框时的快照覆盖后来记住的证书。 */
fun Settings.withRelay(
    original: String?,
    address: String,
    fp: String,
    name: String = "",
    forget: Boolean = false,
    share: Boolean? = null,
): Settings {
    val old = original?.let { relay(it) ?: return this }
    val addr = old?.server?.takeIf { it.equals(address.trim(), true) } ?: address.trim()
    val pin = Relay.normalizeFp(fp) ?: return this
    if (!Relay.validAddress(addr) || servers.any { it.server != original && it.server.equals(addr, true) }) return this
    val learned = old?.remembered?.takeIf { !forget && addr == original && pin.isEmpty() && old.fingerprint.isBlank() }
    if (original == server) {
        return copy(server = addr, fingerprint = pin, trustedServer = if (learned == null) "" else addr, trustedFp = learned.orEmpty())
    }
    val entry = Relay(addr, pin, name.trim().take(Relay.MAX_NAME), learned, share = share ?: (old?.share ?: false))
    if (old == null) {
        if (relays.size >= Relay.MAX_EXTRA) return this
        return copy(relays = relays + entry, selectedServer = addr)
    }
    return copy(
        relays = relays.map { if (it.server == original) entry else it },
        selectedServer = if (selectedServer == original) addr else selectedServer,
    )
}

fun Settings.withoutRelay(address: String) = copy(
    relays = relays.filterNot { it.server == address },
    selectedServer = if (selectedServer == address) "" else selectedServer,
)

fun Settings.withTrust(address: String, fp: String): Settings {
    val old = relay(address) ?: return this
    if (old.fingerprint.isNotBlank() || old.remembered != null) return this
    val learned = Relay.normalizeFp(fp)?.ifEmpty { null } ?: return this
    if (address == server) return copy(trustedServer = address, trustedFp = learned)
    return copy(relays = relays.map { if (it.server == address) it.copy(remembered = learned) else it })
}
