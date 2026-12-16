<?php

namespace App\Http\Controllers;

use Illuminate\Http\JsonResponse;
use Illuminate\Http\Request;

/**
 * YaziVer request signer.
 *
 * Setup:
 *   1) Create the site in YaziVer ("Create"), or run: yaziver add-site https://mesutkurt.net
 *   2) Add the private key to .env as YAZIVER_SECRET_KEY=...
 *   3) config/services.php:
 *        'yaziver' => ['secret_key' => env('YAZIVER_SECRET_KEY')],
 *   4) routes/web.php:
 *        Route::post('/yaziver/sign', [YaziVerController::class, 'sign'])
 *            ->middleware(['auth', 'throttle:240,1']);
 *
 * Only PHP's built-in sodium extension is required (PHP 7.2+). No OpenSSL certificate,
 * no expiring files, no extra packages.
 */
class YaziVerController extends Controller
{
    public function sign(Request $request): JsonResponse
    {
        // Optional: only let users who are allowed to print get a signature:
        // $this->authorize('print-labels');

        $data = $request->validate([
            // <call>\n<id>\n<timestamp>\n<sha256 hex>
            'message' => ['required', 'string', 'max:256', 'regex:/\A[a-z]+\.[a-z]+\n[A-Za-z0-9_-]{1,64}\n\d{10,16}\n[0-9a-f]{64}\z/'],
        ]);

        $secretKey = base64_decode((string) config('services.yaziver.secret_key'), true);
        if ($secretKey === false || strlen($secretKey) !== SODIUM_CRYPTO_SIGN_SECRETKEYBYTES) {
            abort(500, 'YAZIVER_SECRET_KEY is missing or invalid');
        }

        $signature = sodium_crypto_sign_detached($data['message'], $secretKey);

        return response()->json(['signature' => base64_encode($signature)]);
    }
}
