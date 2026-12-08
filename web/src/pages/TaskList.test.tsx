import { describe, expect, it } from 'vitest';
import { fireEvent, render, screen } from '@testing-library/react';
import { TaskList } from './TaskList.tsx';
import type { Task } from '../types.ts';

const task = (o: Partial<Task>): Task => ({ id: 't-1', title: 'Title', description: '', agent: 'engineer', dependsOn: [], covers: [], status: 'pending', attempts: 0, ...o });

describe('TaskList', () => {
  it('renders the label and title-only rows', () => {
    const { container } = render(<TaskList tasks={[task({ id: 't-1', title: 'One' }), task({ id: 't-2', title: 'Two', agent: 'tester' })]} />);
    expect(screen.getByText('Tasks')).toBeTruthy();
    const rows = container.querySelectorAll('li');
    expect(rows.length).toBe(2);
    expect(rows[0].textContent).toBe('One');
    expect(rows[1].textContent).toBe('Two');
  });

  it('uses a distinct icon label per status, hollow circle for pending', () => {
    const statuses = ['done', 'running', 'pending', 'failed', 'blocked'] as const;
    const { container } = render(<TaskList tasks={statuses.map((s) => task({ id: s, title: s, status: s }))} />);
    const labels = ['Done', 'Working', 'Waiting', 'Failed', 'Blocked'];
    labels.forEach((l) => expect(screen.getByRole('img', { name: l })).toBeTruthy());
    const pending = screen.getByRole('img', { name: 'Waiting' });
    expect(pending.querySelector('.lucide-circle')).toBeTruthy();
    expect(pending.querySelector('.lucide-circle-dot')).toBeNull();
    expect(container.querySelectorAll('.task-ico').length).toBe(5);
  });

  it('is collapsed by default and expands to description, result, error', () => {
    render(<TaskList expandable tasks={[task({ title: 'A', description: 'Desc text', summary: 'Sum text', error: 'Err text' })]} />);
    expect(screen.queryByText('Desc text')).toBeNull();
    expect(screen.queryByText('Result')).toBeNull();
    const btn = screen.getByRole('button');
    expect(btn.getAttribute('aria-expanded')).toBe('false');
    fireEvent.click(btn);
    const html = document.body.innerHTML;
    const [d, r, s, e] = ['Desc text', 'Result', 'Sum text', 'Err text'].map((x) => html.indexOf(x));
    expect(d).toBeGreaterThan(-1);
    expect(d < r && r < s && s < e).toBe(true);
    expect(html).not.toMatch(/Covers|after/);
    fireEvent.click(btn);
    expect(screen.queryByText('Desc text')).toBeNull();
  });

  it('shows only the description when there is no result or error', () => {
    render(<TaskList expandable tasks={[task({ description: 'Just desc' })]} />);
    fireEvent.click(screen.getByRole('button'));
    expect(screen.getByText('Just desc')).toBeTruthy();
    expect(screen.queryByText('Result')).toBeNull();
    expect(document.querySelector('.note')).toBeNull();
  });

  it('shows a failed error while collapsed, once when expanded; hides non-failed error', () => {
    render(<TaskList expandable tasks={[
      task({ id: 'f', title: 'F', status: 'failed', error: 'boom' }),
      task({ id: 'r', title: 'R', status: 'running', error: 'old' }),
    ]} />);
    expect(screen.getAllByText('boom').length).toBe(1);
    expect(screen.queryByText('old')).toBeNull();
    const [fb, rb] = screen.getAllByRole('button');
    fireEvent.click(fb);
    expect(screen.getAllByText('boom').length).toBe(1);
    expect(document.querySelector('.task-err')).toBeNull();
    fireEvent.click(rb);
    expect(screen.getByText('old')).toBeTruthy();
    expect(screen.getAllByText('boom').length).toBe(1);
    expect(document.querySelector('.task-err')?.textContent).toBe('boom');
  });

  it('is static when not expandable', () => {
    const { container } = render(<TaskList tasks={[task({ title: 'S', description: 'hidden desc' })]} />);
    expect(screen.queryByRole('button')).toBeNull();
    expect(container.querySelector('[aria-expanded]')).toBeNull();
    fireEvent.click(screen.getByText('S'));
    expect(screen.queryByText('hidden desc')).toBeNull();
  });

  it('has none of the old copy', () => {
    const { container } = render(<TaskList tasks={[task({ status: 'pending' }), task({ id: 't-2', status: 'running' })]} />);
    const text = container.textContent ?? '';
    for (const s of ['Started', 'Proposed tasks', 'Waiting', 'Working', 'runs in parallel', 'worktree']) expect(text).not.toContain(s);
  });

  it('renders nothing when empty', () => {
    const { container } = render(<TaskList tasks={[]} />);
    expect(container.innerHTML).toBe('');
  });
});
