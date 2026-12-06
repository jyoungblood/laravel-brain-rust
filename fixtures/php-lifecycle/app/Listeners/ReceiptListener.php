<?php
namespace App\Listeners;
use App\Events\OrderPlaced;
use App\Jobs\SendReceipt;
class ReceiptListener { public function handle(OrderPlaced $event) { SendReceipt::dispatch($event->order_id); } }
