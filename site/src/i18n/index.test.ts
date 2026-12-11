import { describe, expect, it } from 'vitest';
import { format } from './index';

describe('format', () => {
  it('replaces repeated placeholders', () => expect(format('{name}: {name}, {count}', { name: 'test', count: 0 })).toBe('test: test, 0'));
  it('throws for a missing variable', () => expect(() => format('{name} {other}', { name: 'test' })).toThrow('other'));
});
