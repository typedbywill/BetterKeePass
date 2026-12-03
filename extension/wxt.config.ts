import { defineConfig } from 'wxt';

export default defineConfig({
  srcDir: 'src',
  manifest: {
    name: 'BetterKeePass',
    description: 'Autofill seguro, TOTP e Passkeys (WebAuthn) integrados ao BetterKeePass.',
    version: '0.1.1',
    permissions: ['nativeMessaging', 'storage', 'activeTab', 'scripting'],
    icons: { 16: 'icon.svg', 32: 'icon.svg', 48: 'icon.svg', 128: 'icon.svg' },
    host_permissions: ['<all_urls>'],
    // ID exigido pelo Firefox para Native Messaging (`allowed_extensions` do manifesto do host).
    browser_specific_settings: {
      gecko: { id: 'betterkeepass@betterkeepass.org' },
    },
  },
});
