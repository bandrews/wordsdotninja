import React from 'react';
import { Link } from 'react-router-dom';
import { Box, Container, IconButton, Paper, Typography } from '@mui/material';
import { Home as HomeIcon } from '@mui/icons-material';
import Footer from './Footer';
import { TEA_FEATURES, TEA_LIMITS } from '../data/teaHelp';
import { teaSearchLink } from '../services/tea';

const Section = ({ title, children }) => (
  <Paper sx={{ p: { xs: 2, sm: 3 }, mb: 3 }}>
    <Typography variant="h5" component="h2" sx={{ mb: 2, fontWeight: 600 }}>{title}</Typography>
    {children}
  </Paper>
);

function TeaGuidePage() {
  return (
    <Box sx={{ minHeight: '100vh', display: 'flex', flexDirection: 'column', bgcolor: 'background.default' }}>
      <Box sx={{ bgcolor: 'primary.main', color: 'white', py: 1.5, px: 2 }}>
        <Container maxWidth="md">
          <Box sx={{ display: 'flex', alignItems: 'center' }}>
            <Typography variant="h5" component="h1" sx={{ fontWeight: 600, flex: 1 }}>TEA syntax</Typography>
            <IconButton component={Link} to="/" color="inherit" title="Back to search"><HomeIcon /></IconButton>
          </Box>
        </Container>
      </Box>

      <Container maxWidth="md" sx={{ flex: 1, py: 3 }}>
        <Typography paragraph>
          If you know the patterns of Ross Beresford’s TEA Crossword Helper, you can use them here
          instead of the <Link to="/guide">standard syntax</Link>. Turn on <strong>TEA syntax</strong> in
          Settings. It is remembered in a cookie on this device, and turning it off deletes the cookie.
          Links to a TEA search work for everyone.
        </Typography>

        <Section title="Patterns">
          <Typography variant="body2" color="text.secondary" paragraph>
            These are the examples from TEA’s own feature list. Click one to try it in the 12Dicts dictionary.
          </Typography>
          {TEA_FEATURES.map((f) => (
            <Box
              key={f.pattern}
              sx={{
                display: 'grid',
                gridTemplateColumns: { xs: '1fr', sm: '180px 180px 1fr' },
                columnGap: 2,
                py: 1,
                borderBottom: '1px solid',
                borderColor: 'divider',
                '&:last-child': { borderBottom: 'none' },
              }}
            >
              <Typography variant="body2">{f.name}</Typography>
              <a href={teaSearchLink(f.pattern, '12dicts')} style={{ fontFamily: 'monospace', fontWeight: 600 }}>
                {f.pattern}
              </a>
              <Box>
                <Typography variant="body2">finds {f.finds}</Typography>
                {f.note && <Typography variant="body2" color="text.secondary">{f.note}</Typography>}
              </Box>
            </Box>
          ))}
        </Section>

        <Section title="Details">
          <Typography paragraph>
            <strong>Spaces and punctuation</strong> are ignored until you use some.{' '}
            <code>breaktheice</code> finds “break the ice”, and so does <code>break*</code>. As soon as a
            template contains a space or other mark, its word breaks have to be exactly where you put
            them. Spaces around a pattern, and inside an anagram, never matter.
          </Typography>
          <Typography paragraph>
            <strong>Anagram balance.</strong> After an answer, <code>+QS</code> means it needed a Q and an S
            that you didn’t specify, and <code>-B</code> means a B was left over.
          </Typography>
          <Typography paragraph>
            <strong>Letters … to …</strong> under the search box is TEA’s Shortest and Longest. It counts
            letters, not spaces.
          </Typography>
          <Typography>
            <strong>Macros and letter variables</strong> have the same options as in TEA, in Settings: what{' '}
            <code>@</code> and <code>#</code> stand for, and whether different digits have to be different
            letters. That is why <code>123454321</code> doesn’t find “malayalam” until you turn it off.
          </Typography>
        </Section>

        <Section title="What doesn’t work the same">
          {TEA_LIMITS.map((l) => (
            <Typography key={l.title} paragraph sx={{ '&:last-child': { mb: 0 } }}>
              <strong>{l.title}.</strong>{' '}
              {l.text.split('`').map((part, i) => (i % 2 ? <code key={i}>{part}</code> : part))}
            </Typography>
          ))}
        </Section>
      </Container>

      <Footer />
    </Box>
  );
}

export default TeaGuidePage;
