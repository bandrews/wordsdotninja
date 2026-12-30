import React from 'react';
import { Link as RouterLink } from 'react-router-dom';
import { Box, Button, Checkbox, FormControlLabel, Link, Typography } from '@mui/material';
import { MIN_LENGTH, MAX_LENGTH } from '../services/tea';

const LENGTHS = Array.from({ length: MAX_LENGTH - MIN_LENGTH + 1 }, (_, i) => MIN_LENGTH + i);

function LengthSelect({ label, value, onChange, unlimited }) {
  return (
    <select
      aria-label={label}
      title={label}
      value={value}
      onChange={(e) => onChange(Number(e.target.value))}
      style={{ font: 'inherit', padding: '1px 2px', border: '1px solid #ccc', borderRadius: 4, background: 'white' }}
    >
      {LENGTHS.map((n) => (
        <option key={n} value={n}>{n === unlimited ? 'any' : n}</option>
      ))}
    </select>
  );
}

/**
 * The line under the search box while TEA syntax is in play. Shows nothing
 * to people who haven't turned TEA on, unless they follow a link to a TEA
 * search.
 *
 * `tea` holds the options of the current search (null: standard syntax),
 * `preferred` says whether the settings ask for TEA.
 */
function TeaBar({ tea, preferred, onChange, onUsePreferred }) {
  if (!tea && !preferred) return null;

  const switchButton = (label) => (
    <Button size="small" onClick={onUsePreferred} sx={{ textTransform: 'none', py: 0, minWidth: 0, fontSize: 'inherit' }}>
      {label}
    </Button>
  );

  return (
    <Box
      sx={{
        mt: 0.75,
        display: 'flex',
        flexWrap: 'wrap',
        alignItems: 'center',
        columnGap: 2,
        rowGap: 0.5,
        fontSize: '0.75rem',
        color: 'text.secondary',
      }}
    >
      {tea ? (
        <>
          <Link component={RouterLink} to="/tea" color="inherit" sx={{ fontWeight: 600 }}>TEA syntax</Link>
          <Box component="span" sx={{ display: 'inline-flex', alignItems: 'center', gap: 0.5 }}>
            Letters
            <LengthSelect
              label="Shortest answer"
              value={tea.shortest}
              unlimited={MIN_LENGTH}
              onChange={(n) => onChange({ ...tea, shortest: n, longest: Math.max(n, tea.longest) })}
            />
            to
            <LengthSelect
              label="Longest answer"
              value={tea.longest}
              unlimited={MAX_LENGTH}
              onChange={(n) => onChange({ ...tea, longest: n, shortest: Math.min(n, tea.shortest) })}
            />
          </Box>
          <FormControlLabel
            control={
              <Checkbox
                size="small"
                checked={tea.phrases}
                onChange={(e) => onChange({ ...tea, phrases: e.target.checked })}
                sx={{ p: 0.25 }}
              />
            }
            label={<Typography component="span" sx={{ fontSize: 'inherit' }}>Include phrases</Typography>}
            sx={{ m: 0 }}
          />
          {!preferred && switchButton('Use standard syntax')}
        </>
      ) : (
        <>
          <span>This link uses standard syntax.</span>
          {switchButton('Switch to TEA')}
        </>
      )}
    </Box>
  );
}

export default TeaBar;
