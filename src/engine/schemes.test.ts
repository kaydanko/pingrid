import { describe, expect, it } from 'vitest';
import { addressProblem, endpointOf, hasTls, schemeInfo, schemeOf, subjectOf } from './schemes';

const problem = (s: string) => addressProblem(new URL(s));

describe('address schemes', () => {
  it('knows default ports, including bracketed IPv6 hosts', () => {
    expect(endpointOf('smtp://mail.example.com')).toEqual({ host: 'mail.example.com', port: 25 });
    expect(endpointOf('postgres://db.local:6543/app')).toEqual({ host: 'db.local', port: 6543 });
    expect(endpointOf('tcp://[::1]:5432')).toEqual({ host: '::1', port: 5432 });
    expect(endpointOf('ping://10.0.0.1').port).toBe(0);
  });

  it('accepts usable addresses and names what is wrong with the rest', () => {
    for (const ok of ['tcp://host:22', 'ssh://github.com', 'ping://1.1.1.1', 'dns://example.com', 'dns://1.1.1.1/example.com?type=MX', 'ntp://pool.ntp.org', 'mqtts://broker:8883'])
      expect(problem(ok), ok).toBeNull();
    expect(problem('tcp://host')).toBe('port');
    expect(problem('tls://host')).toBe('port');
    expect(problem('gopher://host')).toBe('scheme');
    expect(problem('ssh://')).toBe('host');
  });

  it('marks where a certificate can be read', () => {
    expect(['https://a', 'wss://a', 'smtps://a', 'smtp://a', 'imap://a', 'ftp://a', 'postgres://a', 'mysql://a', 'rediss://a', 'tls://a:1'].every(hasTls)).toBe(true);
    expect(['http://a', 'ws://a', 'tcp://a:1', 'ssh://a', 'redis://a', 'mqtt://a', 'ping://a', 'dns://a', 'ntp://a'].some(hasTls)).toBe(false);
  });

  it('keeps ping out of the proxy and everything but web schemes out of the browser', () => {
    expect(schemeInfo('ping://a')?.proxy).toBe(false);
    expect(schemeInfo('ssh://a')).toMatchObject({ browser: false, proxy: true });
    expect(schemeInfo('wss://a')?.browser).toBe(true);
    expect(schemeOf('  SMTPS://Mail.example.com')).toBe('smtps');
  });

  it('names a DNS check after the name it looks up', () => {
    expect(subjectOf('dns://1.1.1.1/one.one.one.one?type=A')).toBe('one.one.one.one');
    expect(subjectOf('dns://example.com')).toBe('example.com');
    expect(subjectOf('tcp://[::1]:22')).toBe('::1');
  });
});
