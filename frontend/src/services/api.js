import axios from 'axios';
import { getBackend, recordPerf, TEA_BACKEND } from './settings';
import { teaToParams } from './tea';
import { DEFAULT_DICTIONARY } from './dictionary';

// The backend (and therefore the base URL, /api or /api-legacy) is chosen
// per request from the user's settings, so switching backends in the
// settings menu takes effect immediately.
const api = axios.create({
  timeout: 60000, // 60 second timeout for search operations
});

// Add request interceptor for logging
api.interceptors.request.use(
  (config) => {
    config.baseURL = config.baseURL || getBackend().baseURL;
    console.log(`API Request: ${config.method?.toUpperCase()} ${config.baseURL}${config.url}`);
    return config;
  },
  (error) => {
    console.error('API Request Error:', error);
    return Promise.reject(error);
  }
);

// Add response interceptor for error handling
api.interceptors.response.use(
  (response) => {
    return response;
  },
  (error) => {
    console.error('API Response Error:', error);

    // Network error - backend unreachable
    if (error.code === 'ERR_NETWORK' || error.message === 'Network Error') {
      const networkError = new Error('Unable to connect to the server. Please check if the backend is running.');
      networkError.isNetworkError = true;
      throw networkError;
    }

    if (error.code === 'ECONNABORTED') {
      throw new Error('Request timed out. The pattern might be too complex.');
    }

    if (error.response?.status >= 500) {
      throw new Error('Server error. Please try again later.');
    }

    if (error.response?.status === 404) {
      throw new Error('API endpoint not found. Please check your configuration.');
    }

    if (error.response?.status === 502 || error.response?.status === 503 || error.response?.status === 504) {
      const gatewayError = new Error('Backend service is unavailable. Please try again later.');
      gatewayError.isNetworkError = true;
      throw gatewayError;
    }

    throw error;
  }
);

/**
 * Get available dictionaries
 */
export const getDictionaries = async () => {
  try {
    const response = await api.get('/dictionaries');
    return response.data;
  } catch (error) {
    console.error('Failed to load dictionaries:', error);
    throw error;
  }
};

/**
 * Search for patterns using the paginated API.
 *
 * The returned object is the API response plus a `perf` field with the
 * browser-measured round trip and whatever timing the backend reported.
 *
 * `tea` holds TEA options (see ./tea) if the query is a TEA pattern. Only the
 * Rust backend understands those, so it is used whatever the settings say.
 */
export const searchPatterns = async (
  query, limit = 50, offset = 0, maxComputation = 1000000, dictionary = DEFAULT_DICTIONARY, tea = null
) => {
  const backend = tea ? TEA_BACKEND : getBackend();
  const started = performance.now();
  try {
    const response = await api.get('/search', {
      baseURL: backend.baseURL,
      params: {
        q: query,
        dictionary,
        limit,
        offset,
        max_computation: maxComputation,
        ...teaToParams(tea),
      },
    });

    const roundTripMs = performance.now() - started;
    // A server from before TEA support ignores the parameter and would
    // answer a different question.
    const data = tea && response.data.syntax !== 'tea'
      ? { ...response.data, results: [], error: "This server doesn't support TEA syntax yet." }
      : response.data;
    const timing = data.timing || null;
    const perf = {
      backend: backend.id,
      backendName: backend.name,
      query,
      tea: !!tea,
      dictionary,
      offset,
      roundTripMs,
      serverMs: timing ? timing.request_ms : null,
      sessionMs: timing ? timing.session_ms : null,
      steps: timing ? timing.steps : null,
      cached: timing ? timing.cached : null,
      results: data.results?.length ?? 0,
      limitReached: !!data.computation_limit_reached,
      error: data.error || null,
    };
    recordPerf(perf);
    return { ...data, perf };
  } catch (error) {
    recordPerf({
      backend: backend.id,
      backendName: backend.name,
      query,
      tea: !!tea,
      dictionary,
      offset,
      roundTripMs: performance.now() - started,
      serverMs: null,
      steps: null,
      cached: null,
      results: 0,
      limitReached: false,
      error: error.response?.data?.detail || error.message || 'request failed',
    });
    if (error.response?.data?.detail) {
      throw new Error(error.response.data.detail);
    }
    throw error;
  }
};

/**
 * Get streaming search results for infinite scroll
 * Note: This would typically use Server-Sent Events or WebSockets
 * For now, we'll use the paginated API
 */
export const searchPatternsStreaming = async function* (query, maxComputation = 1000000, dictionary = DEFAULT_DICTIONARY) {
  let offset = 0;
  const limit = 50;
  let hasMore = true;

  while (hasMore) {
    try {
      const response = await searchPatterns(query, limit, offset, maxComputation, dictionary);

      if (response.error) {
        yield { type: 'error', message: response.error };
        return;
      }

      for (const result of response.results) {
        yield { type: 'result', data: result };
      }

      if (response.computation_limit_reached) {
        yield { type: 'limit_reached', computation: maxComputation };
        return;
      }

      hasMore = response.results.length === limit;
      offset += limit;

      if (!hasMore) {
        yield { type: 'done' };
      }

    } catch (error) {
      yield { type: 'error', message: error.message };
      return;
    }
  }
};

/**
 * Get pattern syntax reference
 */
export const getSyntax = async () => {
  try {
    const response = await api.get('/syntax');
    return response.data;
  } catch (error) {
    console.error('Failed to load syntax reference:', error);
    return [];
  }
};

/**
 * Get example queries
 */
export const getExamples = async () => {
  try {
    const response = await api.get('/examples');
    return response.data;
  } catch (error) {
    console.error('Failed to load examples:', error);
    return [];
  }
};

/**
 * Check API health
 */
export const checkHealth = async () => {
  try {
    const response = await api.get('/health');
    return response.data;
  } catch (error) {
    console.error('Health check failed:', error);
    throw error;
  }
};
