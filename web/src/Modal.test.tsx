import { describe, expect, it } from 'vitest';
import { render, screen } from '@testing-library/react';
import { Modal } from './components.tsx';

describe('Modal', () => {
  it('renders at the app root, not inside the card that opened it', () => {
    const { container } = render(
      <div className="window"><div className="card" data-testid="card"><Modal title="Hi" onClose={() => {}}>Body</Modal></div></div>,
    );
    const dialog = screen.getByRole('dialog');
    expect(screen.getByTestId('card').contains(dialog)).toBe(false);
    expect(container.querySelector('.window')?.contains(dialog) || document.body.contains(dialog)).toBe(true);
  });
});
