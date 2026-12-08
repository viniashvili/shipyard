import { describe, expect, it } from 'vitest';
import { settingsChatModel } from './models.ts';

describe('settingsChatModel', () => {
  it('follows chatModel > models.lead > defaultModel > sonnet', () => {
    expect(settingsChatModel({ chatModel: 'opus', models: { lead: 'haiku' }, defaultModel: 'haiku' })).toBe('opus');
    expect(settingsChatModel({ chatModel: null, models: { lead: 'haiku' }, defaultModel: 'opus' })).toBe('haiku');
    expect(settingsChatModel({ models: {}, defaultModel: 'claude-opus-5-5' })).toBe('claude-opus-5-5');
    expect(settingsChatModel({ models: {}, defaultModel: null })).toBe('sonnet');
    expect(settingsChatModel({})).toBe('sonnet');
  });
  it('skips invalid or empty values', () => {
    expect(settingsChatModel({ chatModel: 'gpt', models: { lead: '  ' }, defaultModel: ' haiku ' })).toBe('haiku');
    expect(settingsChatModel({ chatModel: '', models: { lead: '' }, defaultModel: '' })).toBe('sonnet');
    expect(settingsChatModel({ chatModel: ' Haiku ' })).toBe('haiku');
  });
});
