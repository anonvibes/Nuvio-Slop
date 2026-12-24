import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { MemoryRouter, Route, Routes } from 'react-router-dom';
import { RandomPick } from './RandomPick';

const call = vi.hoisted(() => vi.fn());
vi.mock('../../bridge', () => ({ call: (...args: unknown[]) => call(...args) }));
const media = (id: string, name: string) => ({ id, type: 'movie', name, poster: null, background: null, logo: null, description: 'About it', releaseInfo: '2020', rating: null, genres: [] });

beforeEach(() => { call.mockReset(); });
afterEach(cleanup);

it('picks a title, does not offer it again and opens its details', async () => {
  call.mockResolvedValueOnce({ item: media('a', 'First') }).mockResolvedValueOnce({ item: media('b', 'Second') });
  render(<MemoryRouter><Routes><Route path="/" element={<RandomPick />} /><Route path="/details/:type/:id" element={<p>Details page</p>} /></Routes></MemoryRouter>);
  fireEvent.click(screen.getByRole('button', { name: 'Random title' }));
  expect(await screen.findByRole('heading', { name: 'First' })).toBeInTheDocument();
  fireEvent.click(screen.getByRole('button', { name: 'Shuffle again' }));
  expect(await screen.findByRole('heading', { name: 'Second' })).toBeInTheDocument();
  expect(call).toHaveBeenLastCalledWith('random.pick', { exclude: ['movie:a'] });
  fireEvent.click(screen.getByRole('button', { name: 'View details' }));
  expect(screen.getByText('Details page')).toBeInTheDocument();
});

it('asks for one kind of title and says when none was found', async () => {
  call.mockResolvedValue({});
  render(<MemoryRouter><RandomPick /></MemoryRouter>);
  fireEvent.click(screen.getByRole('button', { name: 'Random title' }));
  fireEvent.click(await screen.findByRole('button', { name: 'Series' }));
  expect(await screen.findByText(/No title found/)).toBeInTheDocument();
  expect(call).toHaveBeenLastCalledWith('random.pick', { type: 'series', exclude: [] });
});
