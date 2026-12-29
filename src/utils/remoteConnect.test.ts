import { describe, expect, it } from 'vitest';
import {
  encodeRemoteConnectCode,
  parseRemoteConnectInput,
} from './remoteConnect';

describe('remoteConnect utils', () => {
  it('round-trips full profile including UTF-8 nodeName and CF Access headers', () => {
    const code = encodeRemoteConnectCode({
      url: 'https://vault.example.com/',
      token: 'mv_live_token_123456',
      cfAccessClientId: 'cf-id-abc.access',
      cfAccessClientSecret: 'cf-secret-xyz',
      nodeName: '家里 NAS 主库',
    });

    expect(code.startsWith('mmdvault://connect?v=1&data=')).toBe(true);
    const dataParam = code.slice('mmdvault://connect?v=1&data='.length);
    expect(dataParam).not.toMatch(/[+/=]/);

    const parsed = parseRemoteConnectInput(code);
    expect(parsed.ok).toBe(true);
    if (!parsed.ok) return;
    expect(parsed.source).toBe('uri');
    expect(parsed.profile).toEqual({
      url: 'https://vault.example.com',
      token: 'mv_live_token_123456',
      cfAccessClientId: 'cf-id-abc.access',
      cfAccessClientSecret: 'cf-secret-xyz',
      nodeName: '家里 NAS 主库',
    });
  });

  it('round-trips minimal URL-only profile cleanly', () => {
    const code = encodeRemoteConnectCode({ url: 'http://192.168.31.77:17420' });
    const parsed = parseRemoteConnectInput(code);
    expect(parsed).toEqual({
      ok: true,
      source: 'uri',
      profile: { url: 'http://192.168.31.77:17420' },
    });
  });

  it('parses raw JSON config including alternate key names', () => {
    const parsed = parseRemoteConnectInput(
      JSON.stringify({
        url: 'https://nas.demo.org:17420/',
        token: 'tok-999',
        cfAccessClientId: 'id-1',
        cfAccessClientSecret: 'sec-1',
      }),
    );
    expect(parsed).toEqual({
      ok: true,
      source: 'json',
      profile: {
        url: 'https://nas.demo.org:17420',
        token: 'tok-999',
        cfAccessClientId: 'id-1',
        cfAccessClientSecret: 'sec-1',
      },
    });
  });

  it('parses bare http(s) URLs and trims trailing slash', () => {
    expect(parseRemoteConnectInput('http://192.168.1.50:17420///')).toEqual({
      ok: true,
      source: 'url',
      profile: { url: 'http://192.168.1.50:17420' },
    });
  });

  it('rejects invalid schemes, malformed URIs, and corrupted JSON', () => {
    expect(() =>
      encodeRemoteConnectCode({ url: 'javascript:alert(1)' }),
    ).toThrow();
    expect(parseRemoteConnectInput('ftp://nas.local/vault').ok).toBe(false);
    expect(parseRemoteConnectInput('javascript:alert(1)').ok).toBe(false);
    expect(parseRemoteConnectInput('mmdvault://other?v=1&data=abc').ok).toBe(false);
    expect(parseRemoteConnectInput('mmdvault://connect?v=1&data=***bad***').ok).toBe(false);
    expect(parseRemoteConnectInput('mmdvault://connect?v=9&data=e30').ok).toBe(false);
    expect(parseRemoteConnectInput('{not valid json').ok).toBe(false);
    expect(parseRemoteConnectInput('   ').ok).toBe(false);
  });
});
