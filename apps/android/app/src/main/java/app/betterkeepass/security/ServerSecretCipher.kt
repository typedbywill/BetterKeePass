package app.betterkeepass.security

import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec
import javax.inject.Inject
import javax.inject.Singleton

/**
 * Cifra a senha do servidor (WebDAV) com uma chave AES-GCM que nunca sai do Android Keystore.
 * Diferente da chave biométrica, não exige autenticação: a senha do servidor sozinha não abre o cofre
 * (ainda é preciso a chave mestra), ela só evita redigitar a senha de aplicativo a cada abertura.
 */
@Singleton
class ServerSecretCipher @Inject constructor() {

    private val keyAlias = "betterkeepass_server_secret_key"
    private val keystoreProvider = "AndroidKeyStore"
    private val transformation =
        "${KeyProperties.KEY_ALGORITHM_AES}/${KeyProperties.BLOCK_MODE_GCM}/${KeyProperties.ENCRYPTION_PADDING_NONE}"

    /** Devolve `iv:ciphertext` em Base64. */
    fun encrypt(plain: String): String {
        val cipher = Cipher.getInstance(transformation).apply { init(Cipher.ENCRYPT_MODE, getOrCreateKey()) }
        val ct = cipher.doFinal(plain.toByteArray(Charsets.UTF_8))
        return Base64.encodeToString(cipher.iv, Base64.NO_WRAP) + ":" + Base64.encodeToString(ct, Base64.NO_WRAP)
    }

    /** `null` se o valor estiver corrompido ou a chave tiver sido perdida (o usuário digita de novo). */
    fun decrypt(encoded: String): String? = runCatching {
        val (iv, ct) = encoded.split(":", limit = 2)
        val key = getExistingKey() ?: return null
        val cipher = Cipher.getInstance(transformation).apply {
            init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(128, Base64.decode(iv, Base64.NO_WRAP)))
        }
        String(cipher.doFinal(Base64.decode(ct, Base64.NO_WRAP)), Charsets.UTF_8)
    }.getOrNull()

    private fun getExistingKey(): SecretKey? {
        val keyStore = KeyStore.getInstance(keystoreProvider).apply { load(null) }
        return keyStore.getKey(keyAlias, null) as? SecretKey
    }

    private fun getOrCreateKey(): SecretKey {
        getExistingKey()?.let { return it }
        val generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, keystoreProvider)
        generator.init(
            KeyGenParameterSpec.Builder(
                keyAlias,
                KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT,
            )
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .setKeySize(256)
                .build(),
        )
        return generator.generateKey()
    }
}
