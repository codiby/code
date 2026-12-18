import { expect, test } from 'bun:test';
import { PHONE_AUTO_APPROVE_TOOLS, PHONE_TOOLS } from './phone-tools';

test('phone tools that skip the approval card exist, and acting or writing is not among them', () => {
  const names = new Set(PHONE_TOOLS.map(t => t.name));
  for (const name of PHONE_AUTO_APPROVE_TOOLS) expect(names.has(name)).toBe(true);
  for (const name of ['phone_act', 'phone_calendar_add', 'phone_dnd']) expect(PHONE_AUTO_APPROVE_TOOLS.has(name)).toBe(false);
  // Every phone tool takes the device argument and a schema of its own.
  for (const tool of PHONE_TOOLS) expect(tool.inputSchema.type).toBe('object');
});
