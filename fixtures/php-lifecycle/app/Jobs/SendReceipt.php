<?php
namespace App\Jobs;
use Illuminate\Contracts\Queue\ShouldQueue;
use Illuminate\Foundation\Bus\Dispatchable;
class SendReceipt implements ShouldQueue {
    use Dispatchable;
    public int $tries = 3;
    public int $timeout = 30;
    public function __construct(public int $order_id) {}
    public function handle() {}
}
