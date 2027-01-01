import { afterEach, describe, expect, it } from 'vitest';
import { cleanup, render, screen } from '@testing-library/react';
import { MemoryRouter } from 'react-router-dom';
import { SettingsLanding } from './SettingsLanding';

afterEach(cleanup);

describe('SettingsLanding general rows', () => {
  it('lists Data Saver last, with its own on/off switch beside the link to its page', () => {
    render(<MemoryRouter initialEntries={['/settings?category=general']}><SettingsLanding /></MemoryRouter>);
    const rows = Array.from(document.querySelectorAll('.settings-nav-card > .settings-nav-row'));
    const last = rows.at(-1) as HTMLElement;
    expect(last.querySelector('a')).toHaveAttribute('href', '/settings/data-saver');
    expect(last.querySelector('input[type="checkbox"]')).not.toBeNull();
    expect(screen.getByRole('checkbox', { name: 'Data Saver' })).not.toBeChecked();
  });
});
