<?php

namespace App\Http\Controllers;

use Illuminate\Http\JsonResponse;
use Illuminate\Http\Request;
use Illuminate\Support\Facades\Gate;
use Illuminate\Support\Facades\Log;
use Illuminate\Validation\Rule;

/**
 * YaziVer request signer.
 *
 * The browser sends the whole request (call, id, timestamp and the exact params JSON). This
 * controller checks who is asking and what they want to print, then builds and signs the
 * message itself. It never signs a hash it cannot check: a signature is only as strict as
 * the code that hands it out.
 *
 * Setup:
 *   1) Create the site in YaziVer ("Create"), or run: yaziver add-site https://example.com
 *   2) Add the private key to .env as YAZIVER_SECRET_KEY=... (never send it to the browser)
 *   3) config/services.php:
 *        'yaziver' => ['secret_key' => env('YAZIVER_SECRET_KEY')],
 *   4) Decide who may print, e.g. in AppServiceProvider::boot():
 *        Gate::define('yaziver-print', fn ($user) => $user->can_print);
 *   5) routes/web.php (session auth + CSRF; at most 240 signatures a minute per user):
 *        Route::post('/yaziver/sign', [YaziVerController::class, 'sign'])
 *            ->middleware(['auth', 'throttle:240,1']);
 *
 * Only PHP's built-in sodium extension is required (PHP 8+). No OpenSSL certificate,
 * no expiring files, no extra packages.
 *
 * Large PDFs pass through this endpoint once more, because the params (which include the
 * file) are what gets signed. Raise post_max_size if you print big files, or keep them small.
 */
class YaziVerController extends Controller
{
    /** Calls this site may make. */
    private const CALLS = ['agent.info', 'printers.list', 'printers.default', 'print.raw', 'print.pdf'];

    /** Printers (names or aliases as YaziVer shows them) this site may use. Empty: any. */
    private const PRINTERS = [];

    /** Refuse requests whose time is further than this from ours (YaziVer itself allows 60 s). */
    private const MAX_SKEW_MS = 30000;

    /** Largest params JSON accepted, in bytes. */
    private const MAX_PARAMS = 25 * 1024 * 1024;

    public function sign(Request $request): JsonResponse
    {
        Gate::authorize('yaziver-print');

        $data = $request->validate([
            'call' => ['required', 'string', Rule::in(self::CALLS)],
            'id' => ['required', 'string', 'regex:/\A[A-Za-z0-9._-]{1,64}\z/'],
            'timestamp' => ['required', 'integer'],
            'params' => ['required', 'string'],
        ]);

        $timestamp = (int) $data['timestamp'];
        if (abs((int) floor(microtime(true) * 1000) - $timestamp) > self::MAX_SKEW_MS) {
            abort(422, 'The request time is too far from the server time');
        }

        $paramsJson = $data['params'];
        if (strlen($paramsJson) > self::MAX_PARAMS) {
            abort(413, 'The print job is too large');
        }
        $params = json_decode($paramsJson, true);
        if (!is_array($params)) {
            abort(422, 'params must be a JSON object');
        }

        if (str_starts_with($data['call'], 'print.')) {
            $printer = $params['printer'] ?? null;
            if (!is_string($printer) || $printer === '') {
                abort(422, 'A printer is required');
            }
            if (self::PRINTERS !== [] && !in_array($printer, self::PRINTERS, true)) {
                abort(403, 'This printer is not allowed');
            }
            Log::info('yaziver.sign', [
                'user' => $request->user()?->getAuthIdentifier(),
                'call' => $data['call'],
                'printer' => $printer,
                'bytes' => strlen($paramsJson),
            ]);
        }

        $secretKey = base64_decode((string) config('services.yaziver.secret_key'), true);
        if ($secretKey === false || strlen($secretKey) !== SODIUM_CRYPTO_SIGN_SECRETKEYBYTES) {
            abort(500, 'YAZIVER_SECRET_KEY is missing or invalid');
        }

        // <call>\n<id>\n<timestamp>\n<sha256 hex of the params JSON>, exactly as YaziVer checks it
        $message = implode("\n", [$data['call'], $data['id'], (string) $timestamp, hash('sha256', $paramsJson)]);
        $signature = sodium_crypto_sign_detached($message, $secretKey);
        sodium_memzero($secretKey);

        return response()->json(['signature' => base64_encode($signature)]);
    }
}
